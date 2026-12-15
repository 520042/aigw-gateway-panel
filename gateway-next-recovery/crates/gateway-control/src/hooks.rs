//! `magpie.hooks`: a package's `onRequest`, `onResponse` and `onSignIn`.
//!
//! Magpie calls a hooks file once per agent request, before its middleware:
//!
//! * `onRequest(body, ctx)` may return an object that replaces the request body.
//!   Changing the model, streaming, the client's tools or its tool choice is
//!   rolled back as a failure — those four are the caller's, not a hook's.
//! * `onResponse(reply, ctx)` is a best-effort completion notification. It cannot
//!   change the reply and never holds the live stream.
//! * `onSignIn(event, ctx)` hears that an account must be signed in again; it is
//!   told once until that account works again, and carries no token.
//!
//! Each package gets a warm host (the same line protocol as the routing
//! strategies), so a hook costs a round trip rather than a process start. A hook
//! that throws, times out or returns a non-object is a failure: the body stays as
//! it was, and that request gets no `onResponse`.
use crate::gateway_rpc::GatewayRpc;
use crate::GatewayContext;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// A hook's default budget, and the bounds its own `gatewayTimeoutMs` may set.
const HOOK_DEFAULT_MS: u64 = 1000;
const HOOK_MIN_MS: u64 = 100;
const HOOK_MAX_MS: u64 = 30_000;
/// The whole chain, as the reference clamps it.
const CHAIN_MIN_MS: u64 = 2000;
const CHAIN_MAX_MS: u64 = 10_000;

pub struct HooksHost {
    pub rpc: Arc<GatewayRpc>,
    pub request: bool,
    pub response: bool,
    pub signin: bool,
}

fn registry() -> &'static Mutex<HashMap<PathBuf, Arc<HooksHost>>> {
    static HOSTS: std::sync::OnceLock<Mutex<HashMap<PathBuf, Arc<HooksHost>>>> =
        std::sync::OnceLock::new();
    HOSTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// One enabled package that ships a hooks module, in install order.
struct HooksPackage {
    id: String,
    dir: PathBuf,
}

fn enabled_packages(state: &GatewayContext) -> Vec<HooksPackage> {
    let Ok(all) = state.store.installed_packages() else {
        return Vec::new();
    };
    let Some(root) = state.data_dir.as_deref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for package in all {
        if !package.active {
            continue;
        }
        let manifest: Value = serde_json::from_str(&package.manifest).unwrap_or(Value::Null);
        if manifest.get("hooks").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let dir = crate::materialize::package_dir(root, &package.id);
        if dir.join("package.json").is_file() {
            out.push(HooksPackage {
                id: package.id.clone(),
                dir,
            });
        }
    }
    out
}

fn host_for(package: &HooksPackage) -> Option<Arc<HooksHost>> {
    let mut hosts = registry().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(host) = hosts.get(&package.dir) {
        if host.rpc.alive() {
            return Some(host.clone());
        }
    }
    let rpc = GatewayRpc::spawn_mode(&package.dir, "hooks-serve").ok()?;
    let info = rpc
        .call(json!({ "op": "list" }), Duration::from_secs(5))
        .ok()?;
    let host = Arc::new(HooksHost {
        request: info
            .get("request")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        response: info
            .get("response")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        signin: info.get("signin").and_then(Value::as_bool).unwrap_or(false),
        rpc,
    });
    hosts.insert(package.dir.clone(), host.clone());
    Some(host)
}

/// The `ctx` a hook receives for one request.
///
/// Missing identity fields are empty strings/objects, as the reference
/// specifies: this gateway knows the key, the protocol and the latest user text,
/// and does not invent an agent name it never saw.
/// `agent` is the caller's own label when it sent one (`X-Magpie-Agent`); this
/// gateway has no other way to name the client, and inventing one would be
/// worse. `caller` stays empty for the same reason.
pub fn request_context(
    protocol: &str,
    path: &str,
    body: &Value,
    key_id: Option<&str>,
    key_name: Option<&str>,
    agent: Option<&str>,
) -> Value {
    json!({
        "protocol": protocol,
        "model": body.get("model").cloned().unwrap_or(Value::Null),
        "stream": body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        "path": path,
        "key": key_id
            .map(|id| json!({ "id": id, "name": key_name.unwrap_or("") }))
            .unwrap_or(Value::Null),
        "query": latest_user_text(body),
        "agent": agent.unwrap_or(""),
        "caller": {},
        "session": "",
        "cwd": "",
    })
}

/// The latest user text, excluding tool results and images — what a recall hook
/// searches on.
fn latest_user_text(body: &Value) -> String {
    let Some(messages) = body.get("messages").and_then(Value::as_array) else {
        return String::new();
    };
    for message in messages.iter().rev() {
        if message.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        match message.get("content") {
            Some(Value::String(text)) => return text.clone(),
            Some(Value::Array(parts)) => {
                return parts
                    .iter()
                    .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|part| part.get("text").and_then(Value::as_str))
                    .collect::<String>();
            }
            _ => {}
        }
    }
    String::new()
}

/// What one request's hook chain did.
pub struct RequestHooks {
    /// The body a hook replaced, if any.
    pub replaced: bool,
    /// A hook failed (threw, timed out, or tried to change an immutable field).
    /// Such a request gets no `onResponse`.
    pub failed: bool,
}

/// The four slots a request hook may not change, by their value in the caller's
/// body. Missing and `null` are different, so the whole value is compared.
fn immutable(body: &Value) -> Value {
    json!({
        "model": body.get("model").cloned().unwrap_or(Value::Null),
        "stream": body.get("stream").cloned().unwrap_or(Value::Null),
        "tools": body.get("tools").cloned().unwrap_or(Value::Null),
        "tool_choice": body.get("tool_choice").cloned().unwrap_or(Value::Null),
    })
}

fn timeout_of(options: &Value) -> u64 {
    options
        .get("gatewayTimeoutMs")
        .and_then(Value::as_u64)
        .map(|ms| ms.clamp(HOOK_MIN_MS, HOOK_MAX_MS))
        .unwrap_or(HOOK_DEFAULT_MS)
}

/// Run `onRequest` for every enabled hooks package, in install order.
///
/// `body` is the caller's own JSON (the agent API object), replaced in place when
/// a hook returns another one. The four immutable slots are checked against the
/// body the caller sent, not against the previous hook's result: a hook cannot
/// launder a model change through an earlier one.
pub fn on_request(state: &GatewayContext, ctx: &Value, body: &mut Value) -> RequestHooks {
    let packages = enabled_packages(state);
    if packages.is_empty() {
        return RequestHooks {
            replaced: false,
            failed: false,
        };
    }
    let original = immutable(body);
    let started = Instant::now();
    let mut outcome = RequestHooks {
        replaced: false,
        failed: false,
    };
    let mut budget = 0u64;
    for package in packages {
        let Some(host) = host_for(&package) else {
            continue;
        };
        if !host.request {
            continue;
        }
        // Read per call, not when the host started: changing a package's options
        // applies from the next request, as the reference documents.
        let options = crate::packages::effective_options(state, &package.id);
        let per_hook = timeout_of(&options);
        budget += per_hook;
        let chain_limit = Duration::from_millis(budget.clamp(CHAIN_MIN_MS, CHAIN_MAX_MS));
        if started.elapsed() > chain_limit {
            // The chain already spent its budget; the rest keeps the request.
            outcome.failed = true;
            crate::plugin_stats::record(
                &crate::plugin_stats::scoped(state, &package.id),
                crate::plugin_stats::Call::Request,
                0,
                Some("HOOK_CHAIN_TIMEOUT"),
            );
            break;
        }
        let request = json!({
            "op": "request",
            "body": body.clone(),
            "timeoutMs": per_hook,
            "ctx": hook_ctx(ctx, &options),
        });
        let call_started = Instant::now();
        match host
            .rpc
            .call(request, Duration::from_millis(per_hook + 250))
        {
            Ok(answer) => {
                let ms = call_started.elapsed().as_millis() as u64;
                let Some(replacement) = answer.get("body").cloned().filter(|v| v.is_object())
                else {
                    crate::plugin_stats::record(
                        &crate::plugin_stats::scoped(state, &package.id),
                        crate::plugin_stats::Call::Request,
                        ms,
                        None,
                    );
                    continue;
                };
                if immutable(&replacement) != original {
                    // Rolled back as a failure: none of this hook's work applies.
                    outcome.failed = true;
                    crate::plugin_stats::record(
                        &crate::plugin_stats::scoped(state, &package.id),
                        crate::plugin_stats::Call::Request,
                        ms,
                        Some("HOOK_IMMUTABLE_FIELD"),
                    );
                    continue;
                }
                *body = replacement;
                outcome.replaced = true;
                crate::plugin_stats::record(
                    &crate::plugin_stats::scoped(state, &package.id),
                    crate::plugin_stats::Call::Request,
                    ms,
                    None,
                );
            }
            Err(why) => {
                #[cfg(debug_assertions)]
                eprintln!("hook_request_failed package={} reason={why}", package.id);
                outcome.failed = true;
                crate::plugin_stats::record(
                    &crate::plugin_stats::scoped(state, &package.id),
                    crate::plugin_stats::Call::Request,
                    call_started.elapsed().as_millis() as u64,
                    Some(&why.to_string()),
                );
            }
        }
    }
    outcome
}

fn hook_ctx(ctx: &Value, options: &Value) -> Value {
    let mut out = ctx.as_object().cloned().unwrap_or_default();
    out.insert("options".into(), options.clone());
    Value::Object(out)
}

/// Tell every enabled hook about a finished request. Best effort: a hook that is
/// slow or throws never changes the answer or delays it.
pub fn on_response(state: &GatewayContext, reply: &Value, ctx: &Value) {
    for package in enabled_packages(state) {
        let Some(host) = host_for(&package) else {
            continue;
        };
        if !host.response {
            continue;
        }
        let queued = host.rpc.notify(json!({
            "op": "response",
            "reply": reply,
            "ctx": hook_ctx(ctx, &crate::packages::effective_options(state, &package.id)),
        }));
        crate::plugin_stats::record(
            &crate::plugin_stats::scoped(state, &package.id),
            crate::plugin_stats::Call::Response,
            0,
            (!queued).then_some("NOTIFY_FAILED"),
        );
    }
}

/// Accounts already told their sign-in expired, so a run of 401s tells each hook
/// once. A success clears the entry.
///
/// The set is keyed by gateway instance as well as account: one process can host
/// several gateways (tests do), and one instance's success must not re-arm
/// another instance's suppression.
fn notified() -> &'static Mutex<HashSet<String>> {
    static NOTIFIED: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();
    NOTIFIED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn notice_key(state: &GatewayContext, provider: &str, account: &str) -> String {
    let instance = state
        .data_dir
        .as_deref()
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|| "default".into());
    format!("{instance}\u{0}{provider}\u{0}{account}")
}

/// A credential-level failure: tell the hooks, once per account.
pub fn on_sign_in_expired(state: &GatewayContext, provider: &str, account: &str) {
    let key = notice_key(state, provider, account);
    {
        let mut notified = notified().lock().unwrap_or_else(PoisonError::into_inner);
        if !notified.insert(key) {
            return;
        }
    }
    let event = json!({
        "provider": provider,
        "providerName": provider,
        "account": account,
        "state": "signed-out",
    });
    for package in enabled_packages(state) {
        let Some(host) = host_for(&package) else {
            continue;
        };
        if !host.signin {
            continue;
        }
        let queued = host.rpc.notify(json!({
            "op": "signin",
            "event": event,
            "ctx": hook_ctx(&json!({}), &crate::packages::effective_options(state, &package.id)),
        }));
        crate::plugin_stats::record(
            &crate::plugin_stats::scoped(state, &package.id),
            crate::plugin_stats::Call::SignIn,
            0,
            (!queued).then_some("NOTIFY_FAILED"),
        );
    }
}

/// Watch one finished request's outcome for the hooks: a success clears an
/// account's suppression, a refused credential tells them once.
pub fn observe_sign_in(
    state: &GatewayContext,
    source_id: &str,
    status: &str,
    error_code: Option<&str>,
) {
    let Ok(Some(connection)) = state.store.provider_connection(source_id) else {
        return;
    };
    // One connection is one account here; a key lane is named by its connection.
    let account = connection
        .credential_ref
        .clone()
        .unwrap_or_else(|| connection.id.clone());
    if status == "success" {
        signed_in_again(state, &connection.provider_id, &account);
    } else if error_code == Some("upstream_authentication_failed") {
        on_sign_in_expired(state, &connection.provider_id, &account);
    }
}

/// An account that worked again: the next expiry is told to the hooks anew.
fn signed_in_again(state: &GatewayContext, provider: &str, account: &str) {
    notified()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&notice_key(state, provider, account));
}
