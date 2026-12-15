//! Control-plane client for the out-of-process provider host.
//!
//! The host binary owns QuickJS and package evaluation. This module only hands
//! it an installed tarball and parses the descriptor; no package code runs in
//! gatewayd, and no secret is passed to the host in describe mode.
use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    Json,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    env,
    io::{BufRead, BufReader, Write},
    path::{Path as FsPath, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex, OnceLock},
    time::Duration,
};

const DESCRIBE_TIMEOUT: Duration = Duration::from_secs(15);

enum DescribeError {
    Unavailable,
    Timeout,
    Failed(String),
}

impl DescribeError {
    fn api(self) -> ApiError {
        match self {
            Self::Unavailable => ApiError::new(503, "PROVIDER_HOST_UNAVAILABLE"),
            Self::Timeout => ApiError::new(504, "PROVIDER_HOST_TIMEOUT"),
            Self::Failed(detail) => ApiError::new(422, "PROVIDER_DESCRIBE_FAILED").detail(&detail),
        }
    }
}

pub async fn describe(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let package = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_FOUND"))?;
    let tarball = state
        .store
        .installed_package_tarball(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_FOUND"))?;
    let provider = tokio::task::spawn_blocking(move || describe_tarball(&tarball))
        .await
        .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))?
        .map_err(DescribeError::api)?;
    Ok(Json(json!({
        "package": package.package,
        "version": package.version,
        "provider": provider,
        // The provider descriptor comes from the host that would also run it, so
        // "describe worked" is the evidence that it can run.
        "runnable": true,
        "blocked_reason": Value::Null,
    })))
}

fn describe_tarball(tarball: &[u8]) -> Result<Value, DescribeError> {
    let host = host_path()?;
    let encoded = STANDARD.encode(tarball);
    run_host(&host, &encoded)
}

/// Whether the out-of-process host binary is present, so a caller can say
/// "this build can run it" instead of always answering no.
///
/// The old `runnable: false` was a hardcoded lie once the host learned to run
/// provider/tools/middleware/search hooks: the console told operators a working
/// capability was unavailable, and the only way to find out otherwise was to
/// read the source.
pub fn host_available() -> bool {
    host_path().is_ok()
}

/// The host binary's path, for code that needs to start its own long-lived
/// child (the gateway-module RPC). Same resolution order as every other call.
pub(crate) fn host_executable() -> Result<PathBuf, String> {
    host_path().map_err(|_| "host binary unavailable".to_owned())
}

fn host_path() -> Result<PathBuf, DescribeError> {
    if let Some(path) = env::var_os("GATEWAY_PROVIDER_HOST") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        return Err(DescribeError::Unavailable);
    }
    let exe = env::current_exe().map_err(|_| DescribeError::Unavailable)?;
    let name = format!("gateway-provider-host{}", env::consts::EXE_SUFFIX);
    // Beside the running binary (deployment), or one level up (a test binary
    // runs from target/<triple>/debug/deps while the host sits in debug/).
    let mut candidates = Vec::new();
    if let Some(parent) = exe.parent() {
        candidates.push(parent.join(&name));
        if let Some(grand) = parent.parent() {
            candidates.push(grand.join(&name));
        }
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or(DescribeError::Unavailable)
}

fn run_host(host: &FsPath, encoded: &str) -> Result<Value, DescribeError> {
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| DescribeError::Unavailable)?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| DescribeError::Failed("provider host stdin unavailable".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| DescribeError::Failed("provider host stdout unavailable".into()))?;
    let request = json!({"id": 1, "cmd": "describe", "tarball": encoded});
    writeln!(stdin, "{request}")
        .map_err(|_| DescribeError::Failed("provider host request failed".into()))?;
    stdin.flush().ok();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = match rx.recv_timeout(DESCRIBE_TIMEOUT) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(DescribeError::Timeout);
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    if line.trim().is_empty() {
        return Err(DescribeError::Failed(
            "provider host returned no response".into(),
        ));
    }
    let response: Value = serde_json::from_str(&line)
        .map_err(|_| DescribeError::Failed("provider host returned invalid JSON".into()))?;
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        let detail = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("provider host rejected the package");
        return Err(DescribeError::Failed(detail.chars().take(300).collect()));
    }
    response
        .get("provider")
        .cloned()
        .ok_or_else(|| DescribeError::Failed("provider host returned no provider".into()))
}

/// Runtime enumeration of a package's providers + sign-in methods (magpie host
/// `init` equivalent). Returns `None` when the Node runtime is unavailable or the
/// package cannot be enumerated, so the caller falls back to static extraction
/// and says so honestly. Never fatal to the detail endpoint.
pub fn enumerate_methods(tarball: &[u8]) -> Option<Value> {
    let response = enumerate_tarball(tarball)?;
    response.get("providers").cloned()
}

/// The hook kinds and provider ids a package declares when its factories run.
/// Used only to classify an explicitly allowed unlisted npm package; the
/// enumerator still runs with no network, no spawn and no writes.
pub fn inspect_package(tarball: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    inspect_request(json!({"id": 1, "cmd": "methods", "tarball": STANDARD.encode(tarball)}))
}

/// The same enumeration, run against a package already unpacked on disk.
///
/// This is the form that works for a package with runtime dependencies: its
/// `node_modules` is beside it, and re-extracting the tarball into a temp
/// directory would drop exactly what the install produced.
pub fn inspect_package_dir(dir: &std::path::Path) -> Option<(Vec<String>, Vec<String>)> {
    inspect_request(json!({
        "id": 1,
        "cmd": "methods",
        "dir": dir.to_string_lossy(),
    }))
}

fn inspect_request(request: Value) -> Option<(Vec<String>, Vec<String>)> {
    let response = enumerate_request(&request)?;
    let strings = |key: &str| -> Vec<String> {
        response
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let kinds = strings("kinds");
    let providers = response
        .get("providers")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("id").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some((kinds, providers))
}

fn enumerate_tarball(tarball: &[u8]) -> Option<Value> {
    enumerate_request(&json!({"id": 1, "cmd": "methods", "tarball": STANDARD.encode(tarball)}))
}

fn enumerate_request(request: &Value) -> Option<Value> {
    let host = host_path().ok()?;
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    writeln!(stdin, "{request}").ok()?;
    stdin.flush().ok();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    // The host itself kills Node at 20s; give it a little headroom here.
    let line = match rx.recv_timeout(Duration::from_secs(25)) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let response: Value = serde_json::from_str(line.trim()).ok()?;
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    Some(response)
}

/// One B-type package chat run. A non-stream answer carries its whole body; a
/// streamed answer delivers frames through `frames` as they arrive, so the
/// client sees a stream rather than one late lump.
pub struct PackageChat {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    /// Set for a streamed answer: receives raw SSE text chunks, then closes.
    pub frames: Option<mpsc::Receiver<String>>,
    /// Vendor load reports the plugin made during the call (magpie
    /// `input.magpie.load`). They arrive on the host's stderr, never in the
    /// answer, and the caller feeds them to the metrics table.
    pub loads: Option<mpsc::Receiver<Value>>,
}

/// Run a package's own loader fetch for one request (magpie plugin.Fetch). The
/// package signs and refreshes; the gateway supplies the credential and routes
/// the returned body. `Err` carries the host's own reason so a refused package
/// is not reported as an unavailable host.
pub fn package_chat(
    tarball: &[u8],
    provider_id: &str,
    auth: &Value,
    path: &str,
    body: &Value,
    save_auth: impl FnOnce(&Value) + Send + 'static,
) -> Result<PackageChat, String> {
    let host = host_path().map_err(|_| "host binary unavailable".to_owned())?;
    let encoded = STANDARD.encode(tarball);
    let request = json!({
        "id": 1, "cmd": "chat", "tarball": encoded,
        "provider_id": provider_id, "auth": auth,
        "request": { "path": path, "body": body },
    });
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // The host forwards the plugin's load reports on its stderr; the frame
        // stream on stdout is left untouched.
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "host could not start".to_owned())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "host stdin unavailable".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "host stdout unavailable".to_owned())?;
    let (load_tx, load_rx) = mpsc::channel::<Value>();
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Some(payload) = line.strip_prefix("GW-LOAD ") {
                    if let Ok(value) = serde_json::from_str::<Value>(payload) {
                        let _ = load_tx.send(value);
                    }
                }
            }
        });
    }
    writeln!(stdin, "{request}").map_err(|_| "host request failed".to_owned())?;
    stdin.flush().ok();
    drop(stdin);

    // The first line decides the shape: a stream header, a whole body, or a failure.
    let mut reader = BufReader::new(stdout);
    let (tx_first, rx_first) = mpsc::channel();
    // The reader thread owns the Child so it can always reap it, including when
    // this call returns early on a failure.
    std::thread::spawn(move || {
        let mut line = String::new();
        let ok = BufRead::read_line(&mut reader, &mut line).is_ok();
        let _ = tx_first.send((ok, line, reader, child));
    });
    let (ok, line, mut reader, mut child) = match rx_first.recv_timeout(Duration::from_secs(130)) {
        Ok(v) => v,
        Err(_) => return Err("package chat timed out".to_owned()),
    };
    if !ok || line.trim().is_empty() {
        let _ = child.kill();
        let _ = child.wait();
        return Err("host returned nothing".to_owned());
    }
    let head: Value =
        serde_json::from_str(line.trim()).map_err(|_| "host returned invalid JSON".to_owned())?;
    if head.get("ok").and_then(Value::as_bool) != Some(true) {
        let _ = child.kill();
        let _ = child.wait();
        let why = head
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("package chat failed");
        return Err(why.chars().take(200).collect());
    }
    let status = head.get("status").and_then(Value::as_u64).unwrap_or(502) as u16;
    let content_type = head
        .get("contentType")
        .and_then(Value::as_str)
        .unwrap_or("application/json")
        .to_owned();

    if head.get("stream").and_then(Value::as_bool) != Some(true) {
        // One-shot: the same line carries the body.
        let _ = child.kill();
        let _ = child.wait();
        if let Some(saved) = head.get("savedAuth").filter(|value| !value.is_null()) {
            save_auth(saved);
        }
        return Ok(PackageChat {
            status,
            content_type,
            body: head
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .as_bytes()
                .to_vec(),
            frames: None,
            loads: Some(load_rx),
        });
    }

    // Streamed: pump chunks to the caller as they arrive. The channel is bounded
    // so a slow client cannot make the host buffer an unbounded answer.
    let (tx, rx) = mpsc::sync_channel::<String>(64);
    std::thread::spawn(move || {
        for line in BufRead::lines(&mut reader) {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(chunk) = value.get("chunk").and_then(Value::as_str) {
                if tx.send(chunk.to_owned()).is_err() {
                    break;
                }
            }
            if value.get("done").and_then(Value::as_bool) == Some(true) {
                // Publish the rotation before the final frame channel closes.
                if let Some(saved) = value.get("savedAuth").filter(|value| !value.is_null()) {
                    save_auth(saved);
                }
                break;
            }
        }
        drop(tx);
        let _ = child.kill();
        let _ = child.wait();
    });
    Ok(PackageChat {
        status,
        content_type,
        body: Vec::new(),
        frames: Some(rx),
        loads: Some(load_rx),
    })
}

/// Run one package hook (usage/checkin/options/import/tools/middleware/search)
/// in the isolated host and return its raw result. None when unavailable.
pub fn package_hook(
    tarball: &[u8],
    provider_id: &str,
    auth: &Value,
    op: &str,
    request: &Value,
) -> Option<Value> {
    let host = host_path().ok()?;
    let encoded = STANDARD.encode(tarball);
    let req = json!({
        "id": 1, "cmd": "hook", "tarball": encoded,
        "provider_id": provider_id, "auth": auth, "op": op, "request": request,
    });
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    writeln!(stdin, "{req}").ok()?;
    stdin.flush().ok();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    // A tool gets the same budget magpie gives one (55 s): a legitimate slow
    // tool would otherwise be killed at 25 s and reported as missing. Every other
    // hook stays short — a middleware hook runs inside a request.
    let budget = if op == "toolcall" {
        Duration::from_secs(55)
    } else {
        Duration::from_secs(25)
    };
    let line = match rx.recv_timeout(budget) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let response: Value = serde_json::from_str(line.trim()).ok()?;
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    response.get("hook").cloned()
}

/// Run an agent package's declarative `connect` in the isolated host.
///
/// Returns `{ agent, patch }`: the module's own metadata and the keys it wants
/// written. Nothing is written here — the caller decides, after the operator
/// confirmed the exact keys.
pub fn agent_connect(
    tarball: &[u8],
    dir: Option<&std::path::Path>,
    input: &Value,
) -> Result<Value, String> {
    let host = host_path().map_err(|_| "host binary unavailable".to_owned())?;
    let mut req = json!({
        "id": 1, "cmd": "agent",
        "tarball": STANDARD.encode(tarball),
        "input": input,
    });
    if let Some(dir) = dir {
        req["dir"] = Value::String(dir.display().to_string());
    }
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "host could not start".to_owned())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "host stdin unavailable".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "host stdout unavailable".to_owned())?;
    writeln!(stdin, "{req}").map_err(|_| "host request failed".to_owned())?;
    stdin.flush().ok();
    drop(stdin);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = match rx.recv_timeout(Duration::from_secs(20)) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("the agent host timed out".to_owned());
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let response: Value = serde_json::from_str(line.trim())
        .map_err(|_| "the agent host returned invalid JSON".to_owned())?;
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        let why = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the agent host failed");
        return Err(why.chars().take(300).collect());
    }
    Ok(json!({
        "agent": response.get("agent").cloned().unwrap_or(Value::Null),
        "patch": response.get("patch").cloned().unwrap_or(Value::Null),
    }))
}

/// One gateway module call: list its strategy names, or order the seats.
///
/// One process per decision, so this is slower than magpie's in-process
/// strategies; the caller falls back to the listed order on any failure.
fn gateway_call(
    tarball: &[u8],
    dir: Option<&std::path::Path>,
    input: &Value,
) -> Result<Value, String> {
    let host = host_path().map_err(|_| "host binary unavailable".to_owned())?;
    let mut req = json!({
        "id": 1, "cmd": "gateway",
        "tarball": STANDARD.encode(tarball),
    });
    if let Some(dir) = dir {
        req["dir"] = Value::String(dir.display().to_string());
    }
    for (key, value) in input.as_object().into_iter().flatten() {
        req[key] = value.clone();
    }
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "host could not start".to_owned())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "host stdin unavailable".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "host stdout unavailable".to_owned())?;
    writeln!(stdin, "{req}").map_err(|_| "host request failed".to_owned())?;
    stdin.flush().ok();
    drop(stdin);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("the strategy host timed out".to_owned());
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let response: Value = serde_json::from_str(line.trim())
        .map_err(|_| "the strategy host returned invalid JSON".to_owned())?;
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        let why = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the strategy failed");
        return Err(why.chars().take(300).collect());
    }
    Ok(response)
}

/// The strategy names a gateway module declares, in declaration order.
pub fn gateway_strategies(
    tarball: &[u8],
    dir: Option<&std::path::Path>,
) -> Result<Vec<String>, String> {
    let response = gateway_call(tarball, dir, &json!({ "op": "list" }))?;
    Ok(response
        .get("strategies")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default())
}

/// Order seats with one gateway module's strategy. The caller validates the
/// answer as a permutation; this only returns what the module produced.
pub fn gateway_order(
    tarball: &[u8],
    dir: Option<&std::path::Path>,
    strategy: &str,
    pool: &Value,
    seats: &[Value],
    options: &Value,
) -> Result<Vec<i64>, String> {
    let response = gateway_call(
        tarball,
        dir,
        &json!({ "op": "run", "strategy": strategy, "pool": pool, "seats": seats, "options": options }),
    )?;
    let order = response
        .get("order")
        .and_then(Value::as_array)
        .ok_or_else(|| "the strategy returned no order".to_owned())?;
    order
        .iter()
        .map(|value| {
            value
                .as_i64()
                .ok_or_else(|| "the strategy returned a non-integer index".to_owned())
        })
        .collect()
}

#[derive(Debug, serde::Deserialize)]
pub struct PackageModelsInput {
    pub api_key: String,
}

pub async fn models(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<PackageModelsInput>,
) -> Result<Json<Value>, ApiError> {
    let package = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_FOUND"))?;
    if !package.active {
        return Err(ApiError::new(409, "PACKAGE_NOT_ENABLED"));
    }
    if input.api_key.trim().is_empty() {
        return Err(ApiError::new(400, "PACKAGE_API_KEY_REQUIRED"));
    }
    let tarball = state
        .store
        .installed_package_tarball(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_FOUND"))?;
    // This diagnostic has no connection, so it knows no provider and seeds no
    // catalogue: it shows what the package itself declares.
    let models = tokio::task::spawn_blocking(move || {
        models_tarball(&tarball, &input.api_key, &serde_json::json!({}))
    })
    .await
    .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))?
    .map_err(|error| match error {
        DescribeError::Unavailable => ApiError::new(503, "PROVIDER_HOST_UNAVAILABLE"),
        DescribeError::Timeout => ApiError::new(504, "PROVIDER_HOST_TIMEOUT"),
        DescribeError::Failed(detail) => {
            ApiError::new(422, "PROVIDER_MODELS_FAILED").detail(&detail)
        }
    })?;
    Ok(Json(json!({
        "package": package.package,
        "version": package.version,
        "models": models,
        "runnable": true,
        "blocked_reason": Value::Null,
    })))
}

fn models_tarball(tarball: &[u8], api_key: &str, catalog: &Value) -> Result<Value, DescribeError> {
    let host = host_path()?;
    let encoded = STANDARD.encode(tarball);
    let mut child = Command::new(&host)
        .arg("models")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| DescribeError::Unavailable)?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| DescribeError::Failed("provider host stdin unavailable".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| DescribeError::Failed("provider host stdout unavailable".into()))?;
    let request = json!({"id": 1, "tarball": encoded, "api_key": api_key, "catalog": catalog});
    writeln!(stdin, "{request}")
        .map_err(|_| DescribeError::Failed("provider host request failed".into()))?;
    stdin.flush().ok();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(DescribeError::Timeout);
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    if line.trim().is_empty() {
        return Err(DescribeError::Failed(
            "provider host returned no response".into(),
        ));
    }
    let response: Value = serde_json::from_str(&line)
        .map_err(|_| DescribeError::Failed("provider host returned invalid JSON".into()))?;
    if response.get("ok").and_then(Value::as_bool) != Some(true) {
        let detail = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("provider host rejected the models call");
        return Err(DescribeError::Failed(detail.chars().take(300).collect()));
    }
    response
        .get("models")
        .cloned()
        .ok_or_else(|| DescribeError::Failed("provider host returned no models".into()))
}

/// Read the package's provider descriptor (config hook) for a connection.
/// This is A-type: the package supplies base URL, models and auth shape; Rust
/// owns the transport. No credential is passed to this call.
pub(crate) async fn package_describe(tarball: Vec<u8>) -> Result<Value, ApiError> {
    tokio::task::spawn_blocking(move || describe_tarball(&tarball))
        .await
        .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))?
        .map_err(DescribeError::api)
}

// ---------------------------------------------------------------------------
// Package-owned sign-in (magpie auth.methods[].authorize)
// ---------------------------------------------------------------------------

/// The authorization page a package's own sign-in handed back.
#[derive(Clone, Debug)]
pub struct PackageLoginFlow {
    pub url: String,
    pub instructions: String,
    pub method: String,
}

/// What the console sees while a package sign-in is outstanding.
#[derive(Clone, Debug, serde::Serialize)]
pub struct PackageLoginSnapshot {
    pub status: String,
    /// The package provider this sign-in belongs to, so the poll handler can
    /// store the account without the console repeating it.
    pub provider_id: String,
    /// Installed package identity, stored with the account for later renewal.
    pub package_name: String,
    pub package_version: String,
    #[serde(skip)]
    pub(crate) target: Option<crate::login::LoginTarget>,
    pub url: Option<String>,
    pub instructions: Option<String>,
    pub method: Option<String>,
    pub error: Option<String>,
    /// The package's success payload, once it has arrived. `None` means the flow
    /// is still waiting (or failed).
    pub account: Option<Value>,
}

struct LoginJob {
    provider_id: String,
    package_name: String,
    package_version: String,
    target: Option<crate::login::LoginTarget>,
    /// Where the console writes a pasted authorization code (`method:"code"`).
    code_file: String,
    flow: Option<PackageLoginFlow>,
    status: String,
    account: Option<Value>,
    error: Option<String>,
    /// Set once the success payload has been turned into an account, so two
    /// concurrent polls cannot create two accounts.
    claimed: bool,
    child: Option<Child>,
}

type Job = Arc<Mutex<LoginJob>>;

fn login_jobs() -> &'static Mutex<HashMap<String, Job>> {
    static JOBS: OnceLock<Mutex<HashMap<String, Job>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn login_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    format!(
        "pl_{:x}_{}",
        gateway_domain::now_ms(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// Start a package-owned sign-in. Returns as soon as the package has produced
/// its authorization page; the package's own `callback` keeps polling in the
/// host, and the console polls [`package_login_snapshot`] for the outcome.
pub(crate) fn package_login_start(
    tarball: &[u8],
    provider_id: &str,
    method_index: usize,
    inputs: &Value,
    package_name: &str,
    package_version: &str,
    target: Option<crate::login::LoginTarget>,
) -> Result<(String, PackageLoginFlow), String> {
    let host = host_path().map_err(|_| "host binary unavailable".to_owned())?;
    let encoded = STANDARD.encode(tarball);
    let id = login_id();
    let code_file = std::env::temp_dir().join(format!("{id}.code"));
    let request = json!({
        "id": 1, "cmd": "auth", "tarball": encoded,
        "provider_id": provider_id, "method_index": method_index, "inputs": inputs,
        "code_file": code_file.to_string_lossy(),
    });
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "host could not start".to_owned())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "host stdin unavailable".to_owned())?;
    writeln!(stdin, "{request}").map_err(|_| "host request failed".to_owned())?;
    stdin.flush().ok();
    drop(stdin);
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "host stdout unavailable".to_owned())?;

    let job: Job = Arc::new(Mutex::new(LoginJob {
        provider_id: provider_id.to_owned(),
        package_name: package_name.to_owned(),
        package_version: package_version.to_owned(),
        target,
        code_file: code_file.to_string_lossy().into_owned(),
        flow: None,
        status: "pending".into(),
        account: None,
        error: None,
        claimed: false,
        child: Some(child),
    }));
    let (tx_first, rx_first) = mpsc::channel();
    let reader_job = job.clone();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut sent = false;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => break,
            }
            if line.trim().is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if !sent {
                sent = true;
                let _ = tx_first.send(value.clone());
            }
            if value.get("ok").and_then(Value::as_bool) == Some(false) {
                let mut state = reader_job.lock().unwrap();
                state.status = "failed".into();
                state.error = Some(
                    value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("sign-in failed")
                        .chars()
                        .take(300)
                        .collect(),
                );
                break;
            }
            match value.get("status").and_then(Value::as_str) {
                Some("flow") => {}
                Some("success") => {
                    let mut state = reader_job.lock().unwrap();
                    state.status = "authorized".into();
                    state.account = value.get("account").cloned();
                    break;
                }
                Some("failed") => {
                    let mut state = reader_job.lock().unwrap();
                    state.status = "failed".into();
                    state.error = Some(
                        value
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("sign-in failed")
                            .chars()
                            .take(300)
                            .collect(),
                    );
                    break;
                }
                _ => {}
            }
        }
        let mut state = reader_job.lock().unwrap();
        if state.status == "pending" {
            state.status = "failed".into();
            state
                .error
                .get_or_insert_with(|| "sign-in ended without a result".into());
        }
        if let Some(mut child) = state.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    });

    let first = match rx_first.recv_timeout(Duration::from_secs(45)) {
        Ok(first) => first,
        Err(_) => {
            let mut state = job.lock().unwrap();
            if let Some(mut child) = state.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err("sign-in did not start".to_owned());
        }
    };
    if first.get("ok").and_then(Value::as_bool) != Some(true) {
        let mut state = job.lock().unwrap();
        if let Some(mut child) = state.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        return Err(first
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("sign-in failed")
            .chars()
            .take(300)
            .collect());
    }
    if first.get("status").and_then(Value::as_str) != Some("flow") {
        let mut state = job.lock().unwrap();
        if let Some(mut child) = state.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        return Err("login gave no authorization page".to_owned());
    }
    let flow = PackageLoginFlow {
        url: first
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        instructions: first
            .get("instructions")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        method: first
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_owned(),
    };
    {
        let mut state = job.lock().unwrap();
        state.flow = Some(flow.clone());
    }
    login_jobs().lock().unwrap().insert(id.clone(), job);
    Ok((id, flow))
}

/// Current state of one package sign-in.
pub fn package_login_snapshot(id: &str) -> Option<PackageLoginSnapshot> {
    let job = login_jobs().lock().unwrap().get(id).cloned()?;
    let state = job.lock().unwrap();
    Some(PackageLoginSnapshot {
        status: state.status.clone(),
        provider_id: state.provider_id.clone(),
        package_name: state.package_name.clone(),
        package_version: state.package_version.clone(),
        target: state.target.clone(),
        url: state.flow.as_ref().map(|flow| flow.url.clone()),
        instructions: state.flow.as_ref().map(|flow| flow.instructions.clone()),
        method: state.flow.as_ref().map(|flow| flow.method.clone()),
        error: state.error.clone(),
        account: state.account.clone(),
    })
}

/// Claim the success payload exactly once, so a poll that creates the account
/// cannot race a second poll into a duplicate.
pub fn package_login_take_account(id: &str) -> Option<Value> {
    let job = login_jobs().lock().unwrap().get(id).cloned()?;
    let mut state = job.lock().unwrap();
    if state.claimed || state.status != "authorized" {
        return None;
    }
    state.claimed = true;
    state.account.clone()
}

/// Release a claim when storing the account failed, so the operator can retry
/// the same sign-in instead of starting over.
pub fn package_login_release(id: &str) {
    if let Some(job) = login_jobs().lock().unwrap().get(id).cloned() {
        job.lock().unwrap().claimed = false;
    }
}

/// Hand a pasted authorization code to the package's waiting `callback`.
pub fn package_login_submit_code(id: &str, code: &str) -> bool {
    let Some(job) = login_jobs().lock().unwrap().get(id).cloned() else {
        return false;
    };
    let code_file = job.lock().unwrap().code_file.clone();
    std::fs::write(code_file, code).is_ok()
}

/// Forget a finished sign-in and reap its host process.
pub fn package_login_finish(id: &str) {
    if let Some(job) = login_jobs().lock().unwrap().remove(id) {
        let code_file = {
            let mut state = job.lock().unwrap();
            if let Some(mut child) = state.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            state.code_file.clone()
        };
        let _ = std::fs::remove_file(code_file);
    }
}

/// Abandon an outstanding sign-in.
pub fn package_login_cancel(id: &str) -> bool {
    package_login_finish(id);
    true
}

/// Run the package's own model hook against one connection's credential.
/// The caller owns package identity and credential resolution; this helper only
/// enforces the host boundary and maps failures to stable API errors.
pub(crate) async fn package_models(
    tarball: Vec<u8>,
    api_key: String,
    catalog: Value,
) -> Result<Value, ApiError> {
    tokio::task::spawn_blocking(move || models_tarball(&tarball, &api_key, &catalog))
        .await
        .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))?
        .map_err(DescribeError::api)
}
