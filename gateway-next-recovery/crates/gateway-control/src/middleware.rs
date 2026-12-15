//! Gateway middleware: a package's JavaScript that runs on every agent request
//! **inside the gateway process**, on QuickJS.
//!
//! The reference runs middleware in its own process on an embedded JS engine
//! (moejs) for a measured reason: a streamed reply has thousands of events and
//! each one waits for its hook, which costs about a microsecond in-process and
//! about a millisecond over a process round trip. Everything else here follows
//! its contract:
//!
//! * declaration: `magpie.middleware`, its alias `magpie.gateway`, or one
//!   `*.middleware.js` / `*.gateway.js` file in the package;
//! * `onRequest(body, ctx)` runs after the async request hooks, before routing;
//!   a returned object replaces the body, and **changing the model re-routes the
//!   request** (unlike `magpie.hooks`, where the model is the caller's);
//!   `ctx.reject(status, message)` turns the request away;
//! * `onEvent(event, ctx)` sees each streamed event in the agent's own API;
//!   a returned object replaces it, `null` drops it, nothing keeps it. An
//!   `events` export filters by event name (Chat chunks have no name, so a
//!   middleware that names events does not see Chat streams);
//! * `onResponse(body, ctx)` sees a whole, non-streamed reply;
//! * a failing hook (throw, timeout, non-object return) leaves the request or
//!   event as it was, is counted, and keeps its last error — fail open;
//! * 250 ms per request/reply hook, 50 ms per event, 1 s to load; a module
//!   imports nothing outside the package and has no timers, fetch or Node APIs —
//!   QuickJS gives it none.
//!
//! QuickJS contexts are thread-affine (a `JSRuntime` may not be used from two
//! threads), so each package gets a small pool of **worker threads**, each
//! owning one compiled module. A call is a message to a worker and its answer;
//! the module is compiled once per worker, not per request.
//!
//! What is **not** here yet: `onAccount`, `onProvider`, strategies from the same
//! module. `PLUGIN-GAP-2026-12-05.md` records the gaps and what they cost.
use crate::GatewayContext;
use hmac::{Hmac, Mac};
use rand::RngCore;
use rquickjs::{Context, Function, Object, Runtime, Value as JsValue};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc, Arc, Mutex, PoisonError,
    },
    time::{Duration, Instant},
};

/// The reference's budgets.
const REQUEST_BUDGET_MS: u64 = 250;
const RESPONSE_BUDGET_MS: u64 = 250;
const EVENT_BUDGET_MS: u64 = 50;
/// How long the caller waits for a worker's answer: the hook's own budget plus
/// room for the message and JSON conversion.
const REPLY_SLACK_MS: u64 = 400;
const LOAD_BUDGET_MS: u64 = 1_000;
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;
/// A middleware file this large is a different document.
const MAX_SOURCE_BYTES: u64 = 2 * 1024 * 1024;
/// Workers per package: enough that two slow requests do not queue every other
/// one, few enough that the memory cap stays bounded.
const WORKERS: usize = 2;

/// Which hooks a loaded module exports.
#[derive(Debug, Clone, Copy, Default)]
pub struct Hooks {
    pub request: bool,
    pub response: bool,
    pub event: bool,
    /// Present but not run in this build.
    pub account: bool,
    pub provider: bool,
}

/// One request's chain result.
#[derive(Debug, Default)]
pub struct Outcome {
    /// `ctx.reject` asked for this response; nothing was sent upstream.
    pub rejected: Option<(u16, String)>,
    /// A hook failed; the request still runs with whatever body it had.
    pub failed: bool,
    pub changed: bool,
}

/// What an event hook asked for.
#[derive(Debug)]
pub enum EventOutcome {
    Keep,
    Replace(Value),
    Drop,
}

struct Loaded {
    stamp: Stamp,
    hooks: Hooks,
    /// The names an `events` export allows; `Some([])` means "named events only,
    /// none of these", which is different from no filter at all.
    events: Option<Vec<String>>,
    workers: Vec<mpsc::Sender<Job>>,
    next: AtomicUsize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: u128,
    len: u64,
}

#[derive(Debug, Clone, Copy)]
enum Hook {
    Request,
    Event,
    Response,
    /// Runs per candidate, just before that try is sent.
    Provider,
    /// Runs before a try on a subscription account.
    Account,
    /// Drop one request's `ctx.state` in the worker that holds it.
    Clear,
}

impl Hook {
    fn name(self) -> &'static str {
        match self {
            Hook::Request => "onRequest",
            Hook::Event => "onEvent",
            Hook::Response => "onResponse",
            Hook::Provider => "onProvider",
            Hook::Account => "onAccount",
            Hook::Clear => "",
        }
    }

    fn budget_ms(self) -> u64 {
        match self {
            Hook::Request => REQUEST_BUDGET_MS,
            Hook::Event => EVENT_BUDGET_MS,
            Hook::Response => RESPONSE_BUDGET_MS,
            Hook::Provider => REQUEST_BUDGET_MS,
            Hook::Account => REQUEST_BUDGET_MS,
            Hook::Clear => LOAD_BUDGET_MS,
        }
    }
}

struct Job {
    hook: Hook,
    arg: Value,
    ctx: Value,
    /// Keys `ctx.state` for this request inside the worker. Sticky worker
    /// selection uses it too: every hook of one request must land in the worker
    /// that holds its state.
    state_key: String,
    reply: mpsc::Sender<Result<Call, String>>,
}

fn registry() -> &'static Mutex<HashMap<String, Arc<Loaded>>> {
    static MODULES: std::sync::OnceLock<Mutex<HashMap<String, Arc<Loaded>>>> =
        std::sync::OnceLock::new();
    MODULES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn scoped(state: &GatewayContext, package: &str) -> String {
    let instance = state
        .data_dir
        .as_deref()
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|| "default".into());
    format!("{instance}\u{0}{package}")
}

/// A middleware package: its installed id and the module to load.
struct MiddlewarePackage {
    id: String,
    /// The package's own name; part of an account ref, so two middlewares never
    /// agree on one by accident.
    name: String,
    dir: PathBuf,
}

/// Enabled packages that ship a gateway module, in install order.
///
/// `magpie.gateway` is the reference's alias for `magpie.middleware`; a package
/// that only exports `strategies` is loaded here too and simply has no hooks.
fn enabled(state: &GatewayContext) -> Vec<MiddlewarePackage> {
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
        let dir = crate::materialize::package_dir(root, &package.id);
        if middleware_file(&dir).is_some() {
            out.push(MiddlewarePackage {
                id: package.id.clone(),
                name: package.package.clone(),
                dir,
            });
        }
    }
    out
}

/// The module a package declares, or the one gateway file it ships.
pub(crate) fn middleware_file(dir: &Path) -> Option<PathBuf> {
    let manifest: Value = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let declared = manifest
        .get("magpie")
        .and_then(|magpie| {
            magpie
                .get("middleware")
                .or_else(|| magpie.get("gateway"))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| dir.join(path.trim_start_matches("./")))
        .filter(|path| path.is_file());
    if let Some(path) = declared {
        return Some(path);
    }
    // The reference also accepts a single `*.middleware.js` / `*.gateway.js`
    // file. Two such files are ambiguous, and ambiguity is not a guess.
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).ok()?.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let gateway = name.ends_with(".middleware.js")
            || name.ends_with(".middleware.mjs")
            || name.ends_with(".gateway.js")
            || name.ends_with(".gateway.mjs");
        if gateway && entry.path().is_file() {
            found.push(entry.path());
        }
    }
    (found.len() == 1).then(|| found.remove(0))
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0);
    Some(Stamp {
        modified,
        len: meta.len(),
    })
}

/// Load (or reload) one package's module. A failure to load is a skip, not a
/// request failure: the package simply does nothing.
fn loaded(state: &GatewayContext, package: &MiddlewarePackage) -> Option<Arc<Loaded>> {
    let path = middleware_file(&package.dir)?;
    let mut stamp = stamp_of(&path)?;
    // The declaration itself can change (a package update), so the manifest is
    // part of the stamp.
    if let Some(manifest) = stamp_of(&package.dir.join("package.json")) {
        stamp.modified ^= manifest.modified;
        stamp.len = stamp.len.wrapping_add(manifest.len);
    }
    let key = scoped(state, &package.id);
    {
        let modules = registry().lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(module) = modules.get(&key) {
            if module.stamp == stamp {
                return Some(module.clone());
            }
        }
    }
    let source = std::fs::read_to_string(&path).ok()?;
    if source.len() as u64 > MAX_SOURCE_BYTES {
        return None;
    }
    let mut workers = Vec::new();
    let mut built = None;
    for _ in 0..WORKERS {
        match spawn_worker(source.clone()) {
            Some((worker, hooks, events)) => {
                built.get_or_insert((hooks, events));
                workers.push(worker);
            }
            None => break,
        }
    }
    let (hooks, events) = built?;
    if workers.is_empty() {
        return None;
    }
    let module = Arc::new(Loaded {
        stamp,
        hooks,
        events,
        workers,
        next: AtomicUsize::new(0),
    });
    // Replacing the entry drops the old workers' senders; each thread exits when
    // its channel closes.
    registry()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, module.clone());
    Some(module)
}

/// One thread owning one context: compile once, then answer calls.
fn spawn_worker(source: String) -> Option<(mpsc::Sender<Job>, Hooks, Option<Vec<String>>)> {
    let (jobs, inbox) = mpsc::channel::<Job>();
    let (ready_tx, ready_rx) = mpsc::channel::<Option<(Hooks, Option<Vec<String>>)>>();
    std::thread::Builder::new()
        .name("gateway-middleware".into())
        .spawn(move || {
            let built = build_slot(&source);
            let ready = built
                .as_ref()
                .map(|(_, hooks, events)| (*hooks, events.clone()));
            if ready_tx.send(ready).is_err() {
                return;
            }
            let Some((slot, _, _)) = built else {
                return;
            };
            while let Ok(job) = inbox.recv() {
                // A panic inside QuickJS bindings must cost this call, not the
                // gateway process.
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_hook(&slot, job.hook, &job.arg, &job.ctx, &job.state_key)
                }))
                .unwrap_or_else(|_| Err("the middleware panicked".to_owned()));
                let _ = job.reply.send(outcome);
            }
        })
        .ok()?;
    let (hooks, events) = ready_rx
        .recv_timeout(Duration::from_millis(LOAD_BUDGET_MS))
        .ok()??;
    Some((jobs, hooks, events))
}

/// Compile the module in a fresh context and keep it there.
fn build_slot(source: &str) -> Option<(Slot, Hooks, Option<Vec<String>>)> {
    let runtime = Runtime::new().ok()?;
    runtime.set_memory_limit(MEMORY_LIMIT);
    let base = Instant::now();
    let deadline = Arc::new(AtomicU64::new(LOAD_BUDGET_MS));
    {
        let deadline = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || {
            let deadline = deadline.load(Ordering::Relaxed);
            deadline != 0 && base.elapsed().as_millis() as u64 > deadline
        })));
    }
    let context = Context::full(&runtime).ok()?;
    let (hooks, events) = context.with(|ctx| -> Option<(Hooks, Option<Vec<String>>)> {
        let module = rquickjs::Module::declare(ctx.clone(), "middleware.mjs", source.to_owned())
            .ok()?;
        let (module, promise) = module.eval().ok()?;
        promise.finish::<()>().ok()?;
        let namespace = module.namespace().ok()?;
        ctx.globals().set("__ns", namespace).ok()?;
        // One object for both export styles the reference allows: named hooks and
        // a `default` object; named exports win when both exist. `reject` throws
        // so a hook cannot accidentally continue after turning a request away.
        // One dispatcher for every hook: the argument is always a single value
        // (body or event) plus ctx.
        ctx.eval::<(), _>(
            r#"
            (() => {
              const ns = globalThis.__ns || {};
              const merged = Object.assign({}, (ns.default && typeof ns.default === "object") ? ns.default : {}, ns);
              delete globalThis.__ns;
              globalThis.__mw = merged;
              globalThis.__reject = (status, message) => {
                const error = new Error(message === undefined ? "" : String(message));
                error.__magpieReject = true;
                error.status = (typeof status === "number" && status >= 100 && status <= 599) ? status : 403;
                error.message = message === undefined ? "" : String(message);
                throw error;
              };
              globalThis.__states = globalThis.__states || new Map();
              globalThis.__stateFor = (key) => {
                const now = Date.now();
                for (const [k, v] of globalThis.__states) {
                  if (now - v.at > 300000) globalThis.__states.delete(k);
                }
                let entry = globalThis.__states.get(key);
                if (!entry) {
                  entry = { at: now, state: {} };
                  globalThis.__states.set(key, entry);
                }
                entry.at = now;
                return entry.state;
              };
              globalThis.__clearState = (key) => { globalThis.__states.delete(key); };
              globalThis.__runHook = (hookName, argJson, ctxJson, stateKey) => {
                const hook = globalThis.__mw && globalThis.__mw[hookName];
                if (typeof hook !== "function") return JSON.stringify({ kind: "keep" });
                const ctx = Object.assign(JSON.parse(ctxJson), { reject: globalThis.__reject });
                // `ctx.state` belongs to the request, not the call: every hook of
                // one request sees the same object (the reference keeps it in a
                // per-request runtime). The key is the request id; the worker is
                // chosen by the same key, so the object is where the hooks are.
                ctx.state = stateKey ? globalThis.__stateFor(stateKey) : {};
                let out;
                try { out = hook(JSON.parse(argJson), ctx); } catch (error) {
                  if (error && error.__magpieReject) {
                    return JSON.stringify({ kind: "reject", status: error.status, message: error.message });
                  }
                  throw error;
                }
                if (out && typeof out.then === "function") {
                  return JSON.stringify({ kind: "error", message: hookName + " returned a promise" });
                }
                if (out === undefined) return JSON.stringify({ kind: "keep" });
                if (out === null) return JSON.stringify({ kind: "null" });
                if (typeof out !== "object" || Array.isArray(out)) {
                  return JSON.stringify({ kind: "error", message: hookName + " must return an object" });
                }
                return JSON.stringify({ kind: "body", body: out });
              };
            })();
            "#,
        )
        .ok()?;
        let merged: Object = ctx.globals().get("__mw").ok()?;
        let has = |name: &str| merged.get::<_, Function>(name).is_ok();
        let events = merged
            .get::<_, JsValue>("events")
            .ok()
            .and_then(|value| {
                let array = value.as_array()?;
                let mut names = Vec::new();
                for item in array.iter::<String>() {
                    names.push(item.ok()?);
                }
                Some(names)
            });
        Some((
            Hooks {
                request: has("onRequest"),
                response: has("onResponse"),
                event: has("onEvent"),
                account: has("onAccount"),
                provider: has("onProvider"),
            },
            events,
        ))
    })?;
    deadline.store(0, Ordering::Relaxed);
    Some((Slot { context, deadline }, hooks, events))
}

struct Slot {
    context: Context,
    /// Millis from `base` at which the running call must stop; 0 = none.
    deadline: Arc<AtomicU64>,
}

enum Call {
    Keep,
    Body(Value),
    /// A null return: keep for requests and replies, drop for events.
    Null,
    Reject(u16, String),
}

fn run_hook(
    slot: &Slot,
    hook: Hook,
    arg: &Value,
    ctx: &Value,
    state_key: &str,
) -> Result<Call, String> {
    if let Hook::Clear = hook {
        slot.deadline.store(LOAD_BUDGET_MS, Ordering::Relaxed);
        slot.context.with(|ctx| {
            if let Ok(clear) = ctx.globals().get::<_, Function>("__clearState") {
                let _: Result<(), _> = clear.call((state_key.to_owned(),));
            }
        });
        slot.deadline.store(0, Ordering::Relaxed);
        return Ok(Call::Keep);
    }
    let arg_json = serde_json::to_string(arg).map_err(|error| format!("{error}"))?;
    let ctx_json = serde_json::to_string(ctx).map_err(|error| format!("{error}"))?;
    slot.deadline.store(hook.budget_ms(), Ordering::Relaxed);
    let result = slot.context.with(|ctx| -> Result<String, String> {
        let run: Function = ctx
            .globals()
            .get("__runHook")
            .map_err(|_| "the middleware host is not initialised".to_owned())?;
        run.call::<_, String>((hook.name(), arg_json, ctx_json, state_key.to_owned()))
            .map_err(|error| {
                // A caught exception is only for the last error line; the request
                // proceeds either way.
                let caught: JsValue = ctx.catch();
                caught
                    .as_object()
                    .and_then(|object| object.get::<_, String>("message").ok())
                    .or_else(|| {
                        caught
                            .as_string()
                            .map(|text| text.to_string().unwrap_or_default())
                    })
                    .unwrap_or_else(|| format!("{error}"))
            })
    });
    slot.deadline.store(0, Ordering::Relaxed);
    let answer: Value =
        serde_json::from_str(&result?).map_err(|_| "invalid hook answer".to_owned())?;
    match answer.get("kind").and_then(Value::as_str) {
        Some("keep") => Ok(Call::Keep),
        Some("null") => Ok(Call::Null),
        Some("body") => Ok(Call::Body(
            answer.get("body").cloned().unwrap_or(Value::Null),
        )),
        Some("reject") => Ok(Call::Reject(
            answer
                .get("status")
                .and_then(Value::as_u64)
                .and_then(|status| u16::try_from(status).ok())
                .unwrap_or(403),
            answer
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        )),
        Some("error") => Err(answer
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("the hook failed")
            .to_owned()),
        _ => Err("invalid hook answer".to_owned()),
    }
}

/// One request's hooks must land in the same worker, because `ctx.state` lives
/// there. A stable hash of the request key picks it; calls without a key (a
/// request hook, which has no request id yet) take the next worker.
fn worker_index(key: &str, len: usize, next: &AtomicUsize) -> usize {
    if key.is_empty() {
        return next.fetch_add(1, Ordering::Relaxed) % len;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    (hash as usize) % len
}

impl Loaded {
    fn call(&self, hook: Hook, arg: &Value, ctx: &Value, state_key: &str) -> Result<Call, String> {
        if self.workers.is_empty() {
            return Err("no middleware worker".to_owned());
        }
        let index = worker_index(state_key, self.workers.len(), &self.next);
        let (reply, answer) = mpsc::channel();
        let job = Job {
            hook,
            arg: arg.clone(),
            ctx: ctx.clone(),
            state_key: state_key.to_owned(),
            reply,
        };
        self.workers[index]
            .send(job)
            .map_err(|_| "the middleware worker is gone".to_owned())?;
        match answer.recv_timeout(Duration::from_millis(hook.budget_ms() + REPLY_SLACK_MS)) {
            Ok(result) => result,
            Err(_) => Err("the middleware did not answer in time".to_owned()),
        }
    }
}

fn options_ctx(state: &GatewayContext, package: &str, ctx: &Value) -> Value {
    let mut hook_ctx = ctx.clone();
    if let Some(map) = hook_ctx.as_object_mut() {
        map.insert(
            "options".into(),
            crate::packages::effective_options(state, package),
        );
        // Per request and per middleware, as the reference gives it. This build
        // runs one hook per call, so it is a fresh object each time.
        map.insert("state".into(), json!({}));
    }
    hook_ctx
}

/// Run every enabled middleware's `onRequest`, in install order.
///
/// `ctx` is the caller's context as the request hooks got it; it is rebuilt by
/// the entry after `magpie.hooks` so a middleware sees the body hooks left.
pub fn on_request(state: &GatewayContext, ctx: &Value, body: &mut Value) -> Outcome {
    let mut outcome = Outcome::default();
    for package in enabled(state) {
        let Some(module) = loaded(state, &package) else {
            continue;
        };
        if !module.hooks.request {
            continue;
        }
        let hook_ctx = options_ctx(state, &package.id, ctx);
        let started = Instant::now();
        let result = module.call(Hook::Request, body, &hook_ctx, "");
        let elapsed = started.elapsed().as_millis() as u64;
        let key = crate::plugin_stats::scoped(state, &package.id);
        match result {
            Ok(Call::Keep) | Ok(Call::Null) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    None,
                );
            }
            Ok(Call::Body(next)) => {
                *body = next;
                outcome.changed = true;
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    None,
                );
            }
            Ok(Call::Reject(status, message)) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    None,
                );
                outcome.rejected = Some((status, message));
                return outcome;
            }
            Err(why) => {
                outcome.failed = true;
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    Some(&why),
                );
            }
        }
    }
    outcome
}

/// Run `onEvent` over one event, in install order.
///
/// `name` is the event's own name for protocols that have one (Anthropic
/// Messages and Responses); Chat Completions chunks have none, and a middleware
/// that declares `events` does not see them — as the reference documents.
pub fn on_event(
    state: &GatewayContext,
    ctx: &Value,
    event: &Value,
    name: Option<&str>,
    state_key: &str,
) -> EventOutcome {
    let mut current = event.clone();
    let mut dropped = false;
    for package in enabled(state) {
        let Some(module) = loaded(state, &package) else {
            continue;
        };
        if !module.hooks.event {
            continue;
        }
        if let Some(allowed) = &module.events {
            match name {
                Some(name) if allowed.iter().any(|allowed| allowed == name) => {}
                _ => continue,
            }
        }
        let hook_ctx = options_ctx(state, &package.id, ctx);
        let started = Instant::now();
        let result = module.call(Hook::Event, &current, &hook_ctx, state_key);
        let elapsed = started.elapsed().as_millis() as u64;
        let key = crate::plugin_stats::scoped(state, &package.id);
        match result {
            Ok(Call::Keep) => {
                crate::plugin_stats::record(&key, crate::plugin_stats::Call::Event, elapsed, None);
            }
            Ok(Call::Null) => {
                dropped = true;
                crate::plugin_stats::record(&key, crate::plugin_stats::Call::Event, elapsed, None);
                // A dropped event stops the chain: later middleware would see an
                // event the client will never get.
                break;
            }
            Ok(Call::Body(next)) => {
                current = next;
                crate::plugin_stats::record(&key, crate::plugin_stats::Call::Event, elapsed, None);
            }
            Ok(Call::Reject(_, _)) => {
                // `ctx.reject` is a request-side verb; on an event it cannot turn
                // anything away, so it is a failure that leaves the event as it was.
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Event,
                    elapsed,
                    Some("onEvent called reject"),
                );
            }
            Err(why) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Event,
                    elapsed,
                    Some(&why),
                );
            }
        }
    }
    if dropped {
        EventOutcome::Drop
    } else if current == *event {
        EventOutcome::Keep
    } else {
        EventOutcome::Replace(current)
    }
}

/// Run `onResponse` over a whole, non-streamed reply. Returns whether any hook
/// changed it.
pub fn on_response(
    state: &GatewayContext,
    ctx: &Value,
    reply: &mut Value,
    state_key: &str,
) -> bool {
    let mut changed = false;
    for package in enabled(state) {
        let Some(module) = loaded(state, &package) else {
            continue;
        };
        if !module.hooks.response {
            continue;
        }
        let hook_ctx = options_ctx(state, &package.id, ctx);
        let started = Instant::now();
        let result = module.call(Hook::Response, reply, &hook_ctx, state_key);
        let elapsed = started.elapsed().as_millis() as u64;
        let key = crate::plugin_stats::scoped(state, &package.id);
        match result {
            Ok(Call::Keep) | Ok(Call::Null) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    None,
                );
            }
            Ok(Call::Body(next)) => {
                *reply = next;
                changed = true;
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    None,
                );
            }
            Ok(Call::Reject(_, _)) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    Some("onResponse called reject"),
                );
            }
            Err(why) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    Some(&why),
                );
            }
        }
    }
    changed
}

/// The key that makes account refs stable across restarts, per data directory.
///
/// The reference keeps a random key in `account-ref.key` and never writes over a
/// file it cannot read. This does the same; an unreadable file falls back to a
/// key for this process only, and says so, because a silent change of refs would
/// look like every account had changed plan.
fn account_keys() -> &'static Mutex<HashMap<String, [u8; 32]>> {
    static KEYS: std::sync::OnceLock<Mutex<HashMap<String, [u8; 32]>>> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn account_key(state: &GatewayContext) -> [u8; 32] {
    let instance = state
        .data_dir
        .as_deref()
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|| "default".into());
    if let Some(key) = account_keys()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&instance)
    {
        return *key;
    }
    let path = state
        .data_dir
        .as_deref()
        .map(|dir| dir.join("account-ref.key"));
    let mut key = [0u8; 32];
    let loaded = path
        .as_deref()
        .and_then(|path| std::fs::read(path).ok())
        .filter(|bytes| bytes.len() == key.len())
        .map(|bytes| {
            key.copy_from_slice(&bytes);
            key
        });
    let key = loaded.unwrap_or_else(|| {
        let mut fresh = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut fresh);
        if let Some(path) = path.as_deref() {
            if let Err(error) = std::fs::write(path, fresh) {
                eprintln!(
                    "[account-ref] cannot store the key ({error}); refs are for this process only"
                );
            }
        }
        fresh
    });
    account_keys()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(instance, key);
    key
}

/// One middleware's name for one account: stable across restarts, different per
/// middleware, and not reversible into the account's email or id.
pub(crate) fn account_ref(
    state: &GatewayContext,
    middleware: &str,
    provider: &str,
    account: &str,
) -> String {
    ref_from_key(&account_key(state), middleware, provider, account)
}

/// The ref itself, without the key's storage: same inputs, same ref; a different
/// middleware or provider, a different ref.
fn ref_from_key(key: &[u8], middleware: &str, provider: &str, account: &str) -> String {
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).expect("hmac accepts any key length");
    mac.update(
        format!(
            "{middleware}
{provider}
{account}"
        )
        .to_lowercase()
        .as_bytes(),
    );
    let bytes = mac.finalize().into_bytes();
    bytes[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Run `onAccount` for one subscription account about to be tried.
///
/// Returns true when a middleware asked to pass the account over. The first
/// `{skip: true}` wins; the account is not rested or held against.
pub fn on_account(
    state: &GatewayContext,
    ctx: &Value,
    provider: &str,
    account_id: &str,
    name: &str,
    kind: &str,
    model: &str,
) -> bool {
    for package in enabled(state) {
        let Some(module) = loaded(state, &package) else {
            continue;
        };
        if !module.hooks.account {
            continue;
        }
        let account = json!({
            "ref": account_ref(state, &package.name, provider, account_id),
            "provider": provider,
            "name": name,
            "kind": kind,
            "model": model,
        });
        let mut hook_ctx = options_ctx(state, &package.id, ctx);
        if let Some(map) = hook_ctx.as_object_mut() {
            map.insert("account".into(), account.clone());
        }
        let started = Instant::now();
        let result = module.call(Hook::Account, &account, &hook_ctx, "");
        let elapsed = started.elapsed().as_millis() as u64;
        let key = crate::plugin_stats::scoped(state, &package.id);
        match result {
            Ok(Call::Body(body)) if body.get("skip").and_then(Value::as_bool) == Some(true) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    None,
                );
                return true;
            }
            Ok(Call::Keep) | Ok(Call::Null) | Ok(Call::Body(_)) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    None,
                );
            }
            Ok(Call::Reject(_, _)) => {
                // A request cannot be turned away here; only `{skip:true}` does
                // anything, and a reject is a failure that uses the account.
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    Some("onAccount called reject"),
                );
            }
            Err(why) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    Some(&why),
                );
            }
        }
    }
    false
}

/// Run `onProvider` on the body one candidate is about to be sent, after
/// routing. Every try starts from the body `onRequest` left, so a change for one
/// provider reaches no other — as the reference documents.
pub fn on_provider(
    state: &GatewayContext,
    ctx: &Value,
    provider: &Value,
    body: &mut Value,
) -> bool {
    let mut changed = false;
    for package in enabled(state) {
        let Some(module) = loaded(state, &package) else {
            continue;
        };
        if !module.hooks.provider {
            continue;
        }
        let mut hook_ctx = options_ctx(state, &package.id, ctx);
        if let Some(map) = hook_ctx.as_object_mut() {
            map.insert("provider".into(), provider.clone());
        }
        let started = Instant::now();
        let result = module.call(Hook::Provider, body, &hook_ctx, "");
        let elapsed = started.elapsed().as_millis() as u64;
        let key = crate::plugin_stats::scoped(state, &package.id);
        match result {
            Ok(Call::Keep) | Ok(Call::Null) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    None,
                );
            }
            Ok(Call::Body(next)) => {
                *body = next;
                changed = true;
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    None,
                );
            }
            Ok(Call::Reject(_, _)) => {
                // The request is already routed: `reject` means nothing here.
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    Some("onProvider called reject"),
                );
            }
            Err(why) => {
                crate::plugin_stats::record(
                    &key,
                    crate::plugin_stats::Call::Middleware,
                    elapsed,
                    Some(&why),
                );
            }
        }
    }
    changed
}

/// Drop one request's `ctx.state` from every package that kept one. Called when
/// the request settles, so a stream that ends quietly does not leave state behind.
pub fn clear_request_state(state: &GatewayContext, request_id: &str) {
    for package in enabled(state) {
        let Some(module) = loaded(state, &package) else {
            continue;
        };
        if !(module.hooks.event || module.hooks.response) {
            continue;
        }
        let _ = module.call(Hook::Clear, &Value::Null, &Value::Null, request_id);
    }
}

/// What the console reports for a middleware package: its hooks and which of them
/// this build actually runs.
pub fn hook_summary(state: &GatewayContext, package_id: &str) -> Option<Value> {
    let package = enabled(state)
        .into_iter()
        .find(|package| package.id == package_id)?;
    let module = loaded(state, &package)?;
    Some(json!({
        "request": module.hooks.request,
        "response": module.hooks.response,
        "event": module.hooks.event,
        "account": module.hooks.account,
        "provider": module.hooks.provider,
        "events": module.events,
        "runs": ["onRequest", "onEvent", "onResponse", "onProvider", "onAccount"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_ref_is_stable_per_middleware_and_provider_and_looks_like_a_ref() {
        let key = [7u8; 32];
        let a = ref_from_key(&key, "@acme/mw", "vendor", "acct-1");
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert_eq!(a, ref_from_key(&key, "@acme/mw", "vendor", "acct-1"));
        // Case is folded, as the reference documents.
        assert_eq!(a, ref_from_key(&key, "@acme/mw", "VENDOR", "ACCT-1"));
        assert_ne!(a, ref_from_key(&key, "@acme/other", "vendor", "acct-1"));
        assert_ne!(a, ref_from_key(&key, "@acme/mw", "other", "acct-1"));
        assert_ne!(a, ref_from_key(&[8u8; 32], "@acme/mw", "vendor", "acct-1"));
    }
}
