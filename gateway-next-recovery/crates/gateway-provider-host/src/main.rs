//! Out-of-process Magpie Provider worker.
//!
//! It loads an installed package tarball in memory, evaluates its entry module
//! (resolved from `exports`/`main`/`index.*`, see `entry.rs`) in QuickJS, calls
//! the package's plugin factory and its `config` hook, and returns the provider
//! descriptor over a JSON-lines protocol. It does not read user files,
//! environment variables, run commands or use the network; `fetch` is
//! deliberately disabled in this mode.
mod entry;
mod models_mode;

use anyhow::{anyhow, ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rquickjs::{Context, Function, Module, Object, Promise, Runtime};
use serde::Serialize;
use serde_json::{json, Value as Json};
use std::{
    io::{BufRead, Read, Write},
    time::{Duration, Instant},
};

const MAX_TARBALL_BYTES: usize = 64 * 1024 * 1024;
const MAX_MODULE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_MODELS: usize = 500;

#[derive(Debug, Serialize)]
struct Model {
    id: String,
    name: String,
    context_window: Option<u64>,
    max_output_tokens: Option<u64>,
    modalities: Vec<String>,
    reasoning: bool,
    /// The wire protocol this model's `fetch` is written for, when it is not the
    /// OpenAI-compatible default. `api.npm` is how the reference's AI SDK picks
    /// the request shape; a Kiro plugin rejects anything but `/messages`.
    #[serde(skip_serializing_if = "Option::is_none")]
    wire: Option<String>,
}

#[derive(Debug, Serialize)]
struct Provider {
    id: String,
    name: String,
    base_url: String,
    models: Vec<Model>,
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("models") {
        return models_mode::models_main();
    }
    // A long-lived gateway-module host: this process is a relay between the
    // gateway and one Node child that loads the module once. Keeping the spawn
    // logic here means the permission model has one implementation.
    if args.get(1).map(String::as_str) == Some("gateway-serve") {
        let dir = args
            .get(2)
            .ok_or_else(|| anyhow!("gateway-serve needs a package directory"))?;
        return gateway_serve(std::path::Path::new(dir));
    }
    // A package's gateway request hooks: one long-lived child, one request per
    // line, so `onRequest` costs a round trip instead of a process start.
    if args.get(1).map(String::as_str) == Some("hooks-serve") {
        let dir = args
            .get(2)
            .ok_or_else(|| anyhow!("hooks-serve needs a package directory"))?;
        return hooks_serve(std::path::Path::new(dir));
    }
    // A provider package's factory, kept alive for its own timers (a load
    // report). Requests still run in their own child; this process only hosts
    // the factory.
    if args.get(1).map(String::as_str) == Some("provider-timer") {
        let dir = args
            .get(2)
            .ok_or_else(|| anyhow!("provider-timer needs a package directory"))?;
        return provider_timer(std::path::Path::new(dir));
    }
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        let request: Json = serde_json::from_str(&line).unwrap_or(Json::Null);
        let id = request.get("id").cloned().unwrap_or(Json::Null);
        let response = match request.get("cmd").and_then(Json::as_str) {
            Some("describe") => match request
                .get("tarball")
                .and_then(Json::as_str)
                .ok_or_else(|| anyhow!("tarball is required"))
                .and_then(describe_base64)
            {
                Ok(provider) => json!({"id": id, "ok": true, "provider": provider}),
                Err(error) => json!({"id": id, "ok": false, "error": format!("{error:#}")}),
            },
            Some("methods") => {
                // A materialised package is already unpacked on disk, with its
                // `node_modules` beside it; extracting the tarball again would
                // lose exactly what the install produced.
                let result = match request.get("dir").and_then(Json::as_str) {
                    Some(dir) if !dir.is_empty() => methods_dir(std::path::Path::new(dir)),
                    _ => request
                        .get("tarball")
                        .and_then(Json::as_str)
                        .ok_or_else(|| anyhow!("tarball is required"))
                        .and_then(methods_base64),
                };
                match result {
                    Ok(enumerated) => json!({
                        "id": id,
                        "ok": true,
                        "providers": enumerated.get("providers").cloned().unwrap_or(Json::Array(Vec::new())),
                        "kinds": enumerated.get("kinds").cloned().unwrap_or(Json::Array(Vec::new())),
                    }),
                    Err(error) => json!({"id": id, "ok": false, "error": format!("{error:#}")}),
                }
            }
            // `auth` runs a package-owned sign-in flow. Like `chat`, the runner's
            // own lines (flow URL, then success/failure) are forwarded verbatim.
            Some("auth") => match auth_request(&request) {
                Ok(_) => continue,
                Err(error) => json!({"id": id, "ok": false, "error": format!("{error:#}")}),
            },
            // `chat` forwards the runner's own frames straight through, so on
            // success there is nothing more to reply; only a failure is reported.
            Some("chat") => match chat_request(&request) {
                Ok(_) => continue,
                Err(error) => json!({"id": id, "ok": false, "error": format!("{error:#}")}),
            },
            Some("hook") => match hook_request(&request) {
                Ok(value) => json!({"id": id, "ok": true, "hook": value}),
                Err(error) => json!({"id": id, "ok": false, "error": format!("{error:#}")}),
            },
            // An agent package is declarative: `connect` returns the keys to
            // write. Running it here keeps the module away from the filesystem —
            // the gateway writes, after the operator confirmed.
            // A gateway module's routing strategies. Same shape as the agent
            // command: the module decides, this host only runs it.
            Some("gateway") => match gateway_request(&request) {
                Ok(value) => json!({
                    "id": id,
                    "ok": true,
                    "strategies": value.get("strategies").cloned().unwrap_or(Json::Null),
                    "order": value.get("order").cloned().unwrap_or(Json::Null),
                }),
                Err(error) => json!({"id": id, "ok": false, "error": format!("{error:#}")}),
            },
            Some("agent") => match agent_request(&request) {
                Ok(value) => json!({
                    "id": id,
                    "ok": true,
                    "agent": value.get("agent").cloned().unwrap_or(Json::Null),
                    "patch": value.get("patch").cloned().unwrap_or(Json::Null),
                }),
                Err(error) => json!({"id": id, "ok": false, "error": format!("{error:#}")}),
            },
            Some("shutdown") => {
                writeln!(stdout, "{}", json!({"id": id, "ok": true}))?;
                stdout.flush()?;
                return Ok(());
            }
            _ => json!({"id": id, "ok": false, "error": "unknown command"}),
        };
        writeln!(stdout, "{response}")?;
        stdout.flush()?;
    }
    Ok(())
}

/// Resolve a package's hooks module: `magpie.hooks`, else a single
/// `*.hooks.js|mjs|ts|mts` at the package root.
fn hooks_entry(dir: &std::path::Path) -> Result<String> {
    let manifest: Json = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Json::Null);
    if let Some(entry) = manifest
        .get("magpie")
        .and_then(|magpie| magpie.get("hooks"))
        .and_then(Json::as_str)
        .map(|entry| entry.trim_start_matches("./"))
        .filter(|entry| !entry.is_empty())
    {
        return Ok(entry.to_owned());
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if [".hooks.js", ".hooks.mjs", ".hooks.ts", ".hooks.mts"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        {
            found.push(name);
        }
    }
    match found.len() {
        0 => Err(anyhow!("the package does not declare magpie.hooks")),
        1 => Ok(found.remove(0)),
        _ => Err(anyhow!("the package has more than one hooks module")),
    }
}

/// Serve one package's request hooks for as long as the gateway wants it.
fn hooks_serve(dir: &std::path::Path) -> Result<()> {
    let entry = hooks_entry(dir)?;
    let script = std::env::temp_dir().join(format!("gw-hooks-{}.mjs", run_tag()));
    std::fs::write(&script, HOOKSHOST_MJS).context("write hooks runner")?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let mut child = node_runner(&node, &[dir, script.as_path()], false)?
        .arg(&script)
        .arg(dir)
        .arg(&entry)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| anyhow!("node runtime unavailable"))?;
    let mut child_stdin = child.stdin.take().ok_or_else(|| anyhow!("node stdin"))?;
    let child_stdout = child.stdout.take().ok_or_else(|| anyhow!("node stdout"))?;
    let child_stderr = child.stderr.take().ok_or_else(|| anyhow!("node stderr"))?;
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut line = String::new();
        loop {
            line.clear();
            match std::io::BufRead::read_line(&mut stdin.lock(), &mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if std::io::Write::write_all(&mut child_stdin, line.as_bytes()).is_err() {
                        break;
                    }
                    let _ = std::io::Write::flush(&mut child_stdin);
                }
                Err(_) => break,
            }
        }
    });
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        for line in std::io::BufReader::new(child_stdout)
            .lines()
            .map_while(Result::ok)
        {
            let mut out = std::io::stdout();
            if writeln!(out, "{line}").is_err() {
                break;
            }
            let _ = out.flush();
        }
    });
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(child_stderr)
            .lines()
            .map_while(Result::ok)
        {
            eprintln!("{line}");
        }
    });
    let status = child.wait().context("hooks host wait")?;
    let _ = std::fs::remove_file(&script);
    std::process::exit(if status.success() { 0 } else { 1 });
}

const HOOKSHOST_MJS: &str = include_str!("hookshost.mjs");

/// Keep one provider package's factory alive for its timers.
///
/// The child is `providerserve.mjs`, spawned with the usual permission flags plus
/// the network (a load report is a fetch). This process relays lines, so the
/// gateway sees `GW-LOAD` on stderr and answers on stdout, exactly as it does for
/// the chat host.
fn provider_timer(dir: &std::path::Path) -> Result<()> {
    let manifest: Json = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .ok_or_else(|| anyhow!("provider-timer needs a materialised package"))?;
    let entry = entry::resolve(dir, Some(&manifest))?;
    let script = std::env::temp_dir().join(format!("gw-provider-{}.mjs", run_tag()));
    std::fs::write(&script, PROVIDERSERVE_MJS).context("write provider runner")?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let mut child = node_runner(&node, &[dir, script.as_path()], true)?
        .arg(&script)
        .arg(dir)
        .arg(&entry)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| anyhow!("node runtime unavailable"))?;
    let mut child_stdin = child.stdin.take().ok_or_else(|| anyhow!("node stdin"))?;
    let child_stdout = child.stdout.take().ok_or_else(|| anyhow!("node stdout"))?;
    let child_stderr = child.stderr.take().ok_or_else(|| anyhow!("node stderr"))?;
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut line = String::new();
        loop {
            line.clear();
            match std::io::BufRead::read_line(&mut stdin.lock(), &mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if std::io::Write::write_all(&mut child_stdin, line.as_bytes()).is_err() {
                        break;
                    }
                    let _ = std::io::Write::flush(&mut child_stdin);
                }
                Err(_) => break,
            }
        }
    });
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        for line in std::io::BufReader::new(child_stdout)
            .lines()
            .map_while(Result::ok)
        {
            let mut out = std::io::stdout();
            if writeln!(out, "{line}").is_err() {
                break;
            }
            let _ = out.flush();
        }
    });
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(child_stderr)
            .lines()
            .map_while(Result::ok)
        {
            eprintln!("{line}");
        }
    });
    let status = child.wait().context("provider timer wait")?;
    let _ = std::fs::remove_file(&script);
    std::process::exit(if status.success() { 0 } else { 1 });
}

const PROVIDERSERVE_MJS: &str = include_str!("providerserve.mjs");

/// Serve one gateway module for as long as the gateway wants it.
///
/// The child is spawned with the same permission flags a one-shot call gets:
/// reads limited to the package and the runner, writes and the network denied.
/// This process only relays lines in both directions, so a plugin's code still
/// never runs in the gateway itself.
fn gateway_serve(dir: &std::path::Path) -> Result<()> {
    let entry = gateway_entry(dir)?;
    let script = std::env::temp_dir().join(format!("gw-gateway-{}.mjs", run_tag()));
    std::fs::write(&script, GATEWAYHOST_MJS).context("write gateway runner")?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let mut child = node_runner(&node, &[dir, script.as_path()], false)?
        .arg(&script)
        .arg(dir)
        .arg(&entry)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| anyhow!("node runtime unavailable"))?;
    // The runner file stays until the child exits: removing it after spawn races
    // the child's own read of it, and the failure looks like a missing module.
    let mut child_stdin = child.stdin.take().ok_or_else(|| anyhow!("node stdin"))?;
    let child_stdout = child.stdout.take().ok_or_else(|| anyhow!("node stdout"))?;
    let child_stderr = child.stderr.take().ok_or_else(|| anyhow!("node stderr"))?;

    // gateway -> node
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut line = String::new();
        loop {
            line.clear();
            match std::io::BufRead::read_line(&mut stdin.lock(), &mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if std::io::Write::write_all(&mut child_stdin, line.as_bytes()).is_err() {
                        break;
                    }
                    let _ = std::io::Write::flush(&mut child_stdin);
                }
                Err(_) => break,
            }
        }
        // Dropping the child's stdin is what ends its serve loop.
    });
    // node -> gateway: protocol answers on stdout, plugin logging on stderr.
    std::thread::spawn(move || {
        use std::io::{BufRead, Write};
        for line in std::io::BufReader::new(child_stdout)
            .lines()
            .map_while(Result::ok)
        {
            let mut out = std::io::stdout();
            if writeln!(out, "{line}").is_err() {
                break;
            }
            let _ = out.flush();
        }
    });
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(child_stderr)
            .lines()
            .map_while(Result::ok)
        {
            eprintln!("{line}");
        }
    });
    let status = child.wait().context("gateway host wait")?;
    let _ = std::fs::remove_file(&script);
    std::process::exit(if status.success() { 0 } else { 1 });
}

/// The gateway-strategy runner, embedded so the host binary is self-contained.
const GATEWAYHOST_MJS: &str = include_str!("gatewayhost.mjs");
/// Total budget for one strategy decision, **including** this process's start and
/// the module import. Magpie runs strategies in-process with a 20 ms budget; this
/// host is one process per decision, so the number is larger on purpose and the
/// caller falls back to the listed order when it is missed.
const GATEWAY_TIMEOUT: Duration = Duration::from_secs(2);

/// Resolve a package's gateway module: `magpie.gateway`, else a single
/// `*.gateway.js` / `*.gateway.mjs` at the package root.
fn gateway_entry(dir: &std::path::Path) -> Result<String> {
    let manifest: Json = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Json::Null);
    if let Some(entry) = manifest
        .get("magpie")
        .and_then(|magpie| magpie.get("gateway"))
        .and_then(Json::as_str)
        .map(|entry| entry.trim_start_matches("./"))
        .filter(|entry| !entry.is_empty())
    {
        return Ok(entry.to_owned());
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".gateway.js") || name.ends_with(".gateway.mjs") {
            found.push(name);
        }
    }
    match found.len() {
        0 => Err(anyhow!("the package does not declare magpie.gateway")),
        1 => Ok(found.remove(0)),
        _ => Err(anyhow!("the package has more than one gateway module")),
    }
}

/// Run one gateway module: list its strategy names, or order the seats.
fn gateway_request(request: &Json) -> Result<Json> {
    let dir = match request.get("dir").and_then(Json::as_str) {
        Some(dir)
            if !dir.is_empty() && std::path::Path::new(dir).join("package.json").is_file() =>
        {
            std::path::PathBuf::from(dir)
        }
        _ => {
            let encoded = request
                .get("tarball")
                .and_then(Json::as_str)
                .ok_or_else(|| anyhow!("tarball is required"))?;
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| anyhow!("tarball is not valid base64"))?;
            extract_package(&bytes, "gateway")?.0
        }
    };
    let entry = gateway_entry(&dir)?;
    let input = json!({
        "op": request.get("op").and_then(Json::as_str).unwrap_or("run"),
        "strategy": request.get("strategy").cloned().unwrap_or(Json::Null),
        "pool": request.get("pool").cloned().unwrap_or(Json::Null),
        "seats": request.get("seats").cloned().unwrap_or(Json::Null),
        "options": request.get("options").cloned().unwrap_or_else(|| json!({})),
    });
    let tag = run_tag();
    let script = std::env::temp_dir().join(format!("gw-gateway-{tag}.mjs"));
    std::fs::write(&script, GATEWAYHOST_MJS).context("write gateway runner")?;
    let input_path = std::env::temp_dir().join(format!("gw-gateway-input-{tag}.json"));
    std::fs::write(&input_path, serde_json::to_vec(&input)?).context("write gateway input")?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let mut command = match node_runner(
        &node,
        &[dir.as_path(), script.as_path(), input_path.as_path()],
        false,
    ) {
        Ok(command) => command,
        Err(error) => {
            let _ = std::fs::remove_file(&script);
            let _ = std::fs::remove_file(&input_path);
            return Err(error);
        }
    };
    command.arg(&script).arg(&dir).arg(&entry).arg(&input_path);
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| anyhow!("node runtime unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("node stdout unavailable"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line);
        let _ = tx.send(line);
    });
    let line = match rx.recv_timeout(GATEWAY_TIMEOUT) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&script);
            let _ = std::fs::remove_file(&input_path);
            return Err(anyhow!("the strategy missed its budget"));
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&script);
    let _ = std::fs::remove_file(&input_path);
    let value: Json = serde_json::from_str(line.trim())
        .map_err(|_| anyhow!("the strategy runner returned invalid JSON"))?;
    if value.get("ok").and_then(Json::as_bool) != Some(true) {
        return Err(anyhow!(
            "{}",
            value
                .get("error")
                .and_then(Json::as_str)
                .unwrap_or("the strategy failed")
        ));
    }
    Ok(value)
}

/// The agent runner, embedded so the host binary is self-contained.
const AGENTHOST_MJS: &str = include_str!("agenthost.mjs");
const AGENT_TIMEOUT: Duration = Duration::from_secs(10);

/// Resolve an agent package's module: `magpie.agent` from package.json, else a
/// single `*.agent.js` / `*.agent.mjs` at the package root.
fn agent_entry(dir: &std::path::Path) -> Result<String> {
    let manifest: Json = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Json::Null);
    if let Some(entry) = manifest
        .get("magpie")
        .and_then(|magpie| magpie.get("agent"))
        .and_then(Json::as_str)
        .map(|entry| entry.trim_start_matches("./"))
        .filter(|entry| !entry.is_empty())
    {
        return Ok(entry.to_owned());
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".agent.js") || name.ends_with(".agent.mjs") {
            found.push(name);
        }
    }
    match found.len() {
        0 => Err(anyhow!("the package does not declare magpie.agent")),
        1 => Ok(found.remove(0)),
        // Two candidates is ambiguous: picking one would configure a different
        // agent than the operator installed.
        _ => Err(anyhow!("the package has more than one agent module")),
    }
}

/// Run one agent module's `connect` in an isolated Node child.
///
/// Reads are limited to the package and two scratch files this function creates;
/// writes and the network are denied by Node's permission model.
fn agent_request(request: &Json) -> Result<Json> {
    // A materialised package already has its files (and any node_modules) on
    // disk; extracting the tarball again would lose exactly what the install
    // produced, as it would for `methods`.
    // A package that was never materialised has an empty/stale directory; fall
    // back to the tarball rather than reporting that it declares no agent.
    let dir = match request.get("dir").and_then(Json::as_str) {
        Some(dir)
            if !dir.is_empty() && std::path::Path::new(dir).join("package.json").is_file() =>
        {
            std::path::PathBuf::from(dir)
        }
        _ => {
            let encoded = request
                .get("tarball")
                .and_then(Json::as_str)
                .ok_or_else(|| anyhow!("tarball is required"))?;
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| anyhow!("tarball is not valid base64"))?;
            extract_package(&bytes, "agent")?.0
        }
    };
    let entry = agent_entry(&dir)?;
    let input = request.get("input").cloned().unwrap_or_else(|| json!({}));
    let tag = run_tag();
    let script = std::env::temp_dir().join(format!("gw-agent-{tag}.mjs"));
    std::fs::write(&script, AGENTHOST_MJS).context("write agent runner")?;
    let input_path = std::env::temp_dir().join(format!("gw-agent-input-{tag}.json"));
    std::fs::write(&input_path, serde_json::to_vec(&input)?).context("write agent input")?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let mut command = match node_runner(
        &node,
        &[dir.as_path(), script.as_path(), input_path.as_path()],
        false,
    ) {
        Ok(command) => command,
        Err(error) => {
            let _ = std::fs::remove_file(&script);
            let _ = std::fs::remove_file(&input_path);
            return Err(error);
        }
    };
    command.arg(&script).arg(&dir).arg(&entry).arg(&input_path);
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| anyhow!("node runtime unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("node stdout unavailable"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line);
        let _ = tx.send(line);
    });
    let line = match rx.recv_timeout(AGENT_TIMEOUT) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&script);
            let _ = std::fs::remove_file(&input_path);
            return Err(anyhow!("the agent's connect timed out"));
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&script);
    let _ = std::fs::remove_file(&input_path);
    let value: Json = serde_json::from_str(line.trim())
        .map_err(|_| anyhow!("agent runner returned invalid JSON"))?;
    if value.get("ok").and_then(Json::as_bool) != Some(true) {
        return Err(anyhow!(
            "{}",
            value
                .get("error")
                .and_then(Json::as_str)
                .unwrap_or("the agent's connect failed")
        ));
    }
    Ok(value)
}

/// The Node enumerator, embedded so the host binary is self-contained.
const ENUMERATE_MJS: &str = include_str!("enumerate.mjs");
const METHODS_TIMEOUT: Duration = Duration::from_secs(20);

/// Runtime enumeration of every exported factory's provider + auth.methods,
/// mirroring magpie's host `init`. Runs the embedded enumerator in a Node
/// child (network/spawn/write fail-closed, killed on timeout). The package is
/// extracted as data into a private temp dir; no install script runs.
/// A unique suffix for this run's temp artefacts. The process id alone is not
/// enough: the control plane runs several host children at once (a chat plus one
/// per middleware package), and same-named dirs would be staged and deleted by
/// each other mid-run.
fn run_tag() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// A Node command under Node's permission model.
///
/// Denying child processes by assigning to `node:child_process` exports does not
/// work: ESM namespace bindings are read-only, and a package's own
/// `import { spawn }` keeps the original function. The permission model is
/// enforced by the runtime, so it actually denies spawn and writes. Reads are
/// limited to the package dir and the runner's own files.
fn node_runner(
    node: &str,
    reads: &[&std::path::Path],
    allow_net: bool,
) -> Result<std::process::Command> {
    let flag = permission_flag(node)
        .ok_or_else(|| anyhow!("node runtime lacks the permission model (Node 22.13+ required)"))?;
    let mut command = std::process::Command::new(node);
    command.arg(flag);
    // The runner executes untrusted package code under Node's permission model.
    // An inherited `NODE_OPTIONS` defeats that: a preload such as
    // `--require=/some/shim.cjs` is itself an unlisted read, so every run dies
    // with "hook runner invalid JSON", and a preload that *does* resolve runs
    // outside the allowlist the model was supposed to enforce. The child starts
    // with a clean environment instead.
    command.env_remove("NODE_OPTIONS");
    for path in reads {
        command.arg(format!("--allow-fs-read={}", path.display()));
    }
    // Newer Node permission models also gate network access. A provider call
    // needs it; enumeration must not have it. Older Nodes do not gate net, so a
    // missing --allow-net flag is not an error there.
    if allow_net {
        if let Some(net) = net_flag(node) {
            command.arg(net);
        }
    }
    Ok(command)
}

/// Whether this Node accepts `--allow-net` (Node 25+). Probe once.
fn net_flag(node: &str) -> Option<&'static str> {
    use std::sync::OnceLock;
    static FLAG: OnceLock<Option<&'static str>> = OnceLock::new();
    *FLAG.get_or_init(|| {
        let flag = permission_flag(node)?;
        let ok = std::process::Command::new(node)
            .env_remove("NODE_OPTIONS")
            .arg(flag)
            .arg("--allow-fs-read=*")
            .arg("--allow-net")
            .arg("--eval")
            .arg("0")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        ok.then_some("--allow-net")
    })
}

/// `--permission` is the current spelling; older Node releases still call it
/// `--experimental-permission`. Probe once (a process usually serves one call).
fn permission_flag(node: &str) -> Option<&'static str> {
    use std::sync::OnceLock;
    static FLAG: OnceLock<Option<&'static str>> = OnceLock::new();
    *FLAG.get_or_init(|| {
        for flag in ["--permission", "--experimental-permission"] {
            // The probe must be allowed to read its own `--eval` script. Under
            // the permission model a bare `--eval` is denied fs reads and exits
            // non-zero, which would report every capable Node as unsupported and
            // turn every package call into a hard failure. `--allow-fs-read=*`
            // widens this probe only; the real command below sets its own,
            // narrower read list.
            let ok = std::process::Command::new(node)
                .env_remove("NODE_OPTIONS")
                .arg(flag)
                .arg("--allow-fs-read=*")
                .arg("--eval")
                .arg("0")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if ok {
                return Some(flag);
            }
        }
        None
    })
}

/// Extract a package tarball into a private temp directory and return that
/// directory together with the entry file the package declares.
///
/// The entry is resolved through `entry::resolve`, so a package laid out as
/// `src/index.js` or `magpie/index.mjs` loads exactly like one using
/// `index.mjs` — the previous hard requirement on `package/index.mjs` rejected
/// every other layout, including packages that are on npm today.
fn extract_package(bytes: &[u8], tag: &str) -> Result<(std::path::PathBuf, std::path::PathBuf)> {
    ensure!(
        bytes.len() <= MAX_TARBALL_BYTES,
        "package tarball exceeds the limit"
    );
    ensure!(bytes.starts_with(&[0x1f, 0x8b]), "package is not gzip");
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    let dir = std::env::temp_dir().join(format!("gw-pkg-{tag}-{}", run_tag()));
    std::fs::create_dir_all(&dir).context("create package dir")?;
    let mut wrote = 0usize;
    let mut manifest: Option<Json> = None;
    for entry in archive.entries().context("tar entries")? {
        let mut entry = entry.context("tar entry")?;
        // GitHub's codeload tarballs start with a `pax_global_header`: commit
        // metadata, not a file. It has no path and no content.
        if entry.header().entry_type() == tar::EntryType::XGlobalHeader {
            continue;
        }
        let path = entry.path().context("tar path")?;
        let text = path.to_string_lossy().into_owned();
        ensure!(
            !text.contains('\\') && !text.split('/').any(|p| p == ".."),
            "unsafe tar path"
        );
        // An npm tarball roots everything at `package/`; a codeload repository
        // tarball roots it at `<owner>-<repo>-<sha>/`. Both are the package, so
        // the repository's single top-level directory is stripped the same way.
        let rel = match text.strip_prefix("package/") {
            Some(rel) => rel.to_owned(),
            None => match text.split_once('/') {
                Some((_root, rel)) if !rel.is_empty() => rel.to_owned(),
                _ => continue,
            },
        };
        if rel.is_empty() || rel.ends_with('/') {
            continue;
        }
        let dest = dir.join(&rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let mut buf = Vec::new();
        entry
            .by_ref()
            .take(MAX_MODULE_BYTES + 1)
            .read_to_end(&mut buf)
            .context("read file")?;
        ensure!(
            buf.len() as u64 <= MAX_MODULE_BYTES,
            "file exceeds the limit"
        );
        if rel == "package.json" {
            manifest = serde_json::from_slice(&buf).ok();
        }
        std::fs::write(&dest, &buf).context("write file")?;
        wrote += 1;
        ensure!(wrote <= 4096, "too many files");
    }
    let entry = entry::resolve(&dir, manifest.as_ref())?;
    Ok((dir, entry))
}
fn methods_base64(encoded: &str) -> Result<Json> {
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| anyhow!("tarball is not base64"))?;
    let (dir, _entry) = extract_package(&bytes, "enum")?;
    let manifest = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok());
    // The extraction directory belongs to this call, so it is cleaned up here.
    let outcome = enumerate_any(&dir, &manifest);
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

/// Enumerate a package that is already unpacked on disk.
///
/// Its `node_modules` is beside it, so a package with runtime dependencies
/// resolves them exactly as the installer left them. Nothing is removed: the
/// directory belongs to the enabled package, not to this call.
fn methods_dir(dir: &std::path::Path) -> Result<Json> {
    let manifest = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok());
    enumerate_any(dir, &manifest)
}

/// Try every module a package declares until one yields a plugin.
///
/// A package may publish several entry points for different hosts: OrcaTerm's
/// `exports["."]` is its OpenCode 2.x helper (utilities, no factory) while its
/// magpie plugin is `main`. Stopping at the first name reported "no provider" for
/// a package that plainly has one, so each candidate is tried in declared order
/// and the first non-empty answer wins.
fn enumerate_any(dir: &std::path::Path, manifest: &Option<Json>) -> Result<Json> {
    let entries = entry::resolve_all(dir, manifest.as_ref());
    ensure!(!entries.is_empty(), "package declares no module");
    let mut last: Option<Json> = None;
    for entry in entries {
        match run_enumerator(dir, &entry) {
            Ok(value) => {
                let has_providers = value
                    .get("providers")
                    .and_then(Json::as_array)
                    .is_some_and(|providers| !providers.is_empty());
                let has_kinds = value
                    .get("kinds")
                    .and_then(Json::as_array)
                    .is_some_and(|kinds| !kinds.is_empty());
                if has_providers || has_kinds {
                    return Ok(value);
                }
                last = Some(value);
            }
            Err(_) => continue,
        }
    }
    // Nothing produced a plugin; report the last answer rather than a bare error,
    // so the caller can still see what was tried.
    Ok(last.unwrap_or_else(|| json!({"ok": true, "providers": [], "kinds": []})))
}

fn run_enumerator(dir: &std::path::Path, entry: &std::path::Path) -> Result<Json> {
    let script = std::env::temp_dir().join(format!("gw-enum-{}.mjs", run_tag()));
    std::fs::write(&script, ENUMERATE_MJS).context("write enumerator")?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let mut child = node_runner(&node, &[dir, &script], false)?
        .arg(&script)
        .arg(entry)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| anyhow!("node runtime unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("node stdout unavailable"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line);
        let _ = tx.send(line);
    });
    let line = match rx.recv_timeout(METHODS_TIMEOUT) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&script);
            return Err(anyhow!("enumeration timed out"));
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&script);
    let value: Json = serde_json::from_str(line.trim())
        .map_err(|_| anyhow!("enumerator returned invalid JSON"))?;
    if value.get("ok").and_then(Json::as_bool) != Some(true) {
        return Err(anyhow!(
            "{}",
            value
                .get("error")
                .and_then(Json::as_str)
                .unwrap_or("enumeration failed")
        ));
    }
    Ok(value)
}

/// The Node chat runner, embedded so the host binary is self-contained.
const CHATHOST_MJS: &str = include_str!("chathost.mjs");
const CHAT_TIMEOUT: Duration = Duration::from_secs(120);

/// B-type package chat: run the package's loader fetch in an isolated Node child
/// and return the upstream status/content-type/body for the gateway to forward.
fn chat_request(request: &Json) -> Result<Json> {
    let encoded = request
        .get("tarball")
        .and_then(Json::as_str)
        .ok_or_else(|| anyhow!("tarball required"))?;
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| anyhow!("tarball not base64"))?;
    let (dir, entry) = extract_package(&bytes, "chat")?;
    // Same candidate list as the hook path: a package's `exports["."]` may be a
    // 2.x helper while the plugin factories live in `main`/`index.mjs`.
    let manifest = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok());
    let entries: Vec<String> = entry::resolve_all(&dir, manifest.as_ref())
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let input = json!({
        "dir": dir.to_string_lossy(),
        "entry": entry.to_string_lossy(),
        "entries": entries,
        "providerId": request.get("provider_id").and_then(Json::as_str).unwrap_or(""),
        "auth": request.get("auth").cloned().unwrap_or(Json::Null),
        "request": request.get("request").cloned().unwrap_or(Json::Null),
        "op": "chat",
    });
    let input_file = std::env::temp_dir().join(format!("gw-chat-in-{}.json", run_tag()));
    std::fs::write(&input_file, input.to_string()).context("write chat input")?;
    let script = std::env::temp_dir().join(format!("gw-chat-{}.mjs", run_tag()));
    std::fs::write(&script, CHATHOST_MJS).context("write chat runner")?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let mut child = node_runner(&node, &[&dir, &script, &input_file], true)?
        .arg(&script)
        .arg(&input_file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| anyhow!("node runtime unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("node stdout unavailable"))?;
    // The child's stdout is the frame protocol. Its stderr carries the plugin's
    // own logging and the tagged load reports; only the reports are forwarded,
    // on this host's stderr, where the gateway reads them.
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stderr)
                .lines()
                .map_while(Result::ok)
            {
                if line.starts_with("GW-LOAD ") {
                    eprintln!("{line}");
                }
            }
        });
    }
    // Forward every line the runner emits as it arrives. A streamed answer is
    // many lines (header, chunks, done); reading only the first would drop the
    // body, and waiting for all of them would buffer the stream again.
    let mut out = std::io::BufWriter::new(std::io::stdout());
    let deadline = Instant::now() + CHAT_TIMEOUT;
    let mut failed: Option<String> = None;
    let mut saw_any = false;
    for line in std::io::BufRead::lines(std::io::BufReader::new(stdout)) {
        if Instant::now() > deadline {
            failed = Some("chat timed out".to_owned());
            break;
        }
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        saw_any = true;
        let parsed: Option<Json> = serde_json::from_str(&line).ok();
        if let Some(value) = &parsed {
            if value.get("ok").and_then(Json::as_bool) == Some(false) {
                failed = Some(
                    value
                        .get("error")
                        .and_then(Json::as_str)
                        .unwrap_or("chat failed")
                        .to_owned(),
                );
                break;
            }
        }
        writeln!(out, "{line}")?;
        out.flush()?;
        // A non-stream answer is one line; a stream ends with its done marker.
        let ends = parsed.as_ref().is_some_and(|v| {
            v.get("done").and_then(Json::as_bool) == Some(true)
                || (v.get("body").is_some() && v.get("stream").is_none())
        });
        if ends {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    cleanup(&[&script, &input_file], &dir);
    if let Some(why) = failed {
        return Err(anyhow!("{why}"));
    }
    ensure!(saw_any, "chat runner returned nothing");
    // The frames were already forwarded; this reply only closes the request.
    Ok(json!({"forwarded": true}))
}

/// Package-owned sign-in: run `auth.methods[n].authorize` in the isolated Node
/// runner and forward its flow line, then the final success/failure. The
/// control plane keeps this process alive while the operator signs in; the
/// package's own `callback` does the polling.
const AUTH_TIMEOUT: Duration = Duration::from_secs(15 * 60);

fn auth_request(request: &Json) -> Result<Json> {
    let encoded = request
        .get("tarball")
        .and_then(Json::as_str)
        .ok_or_else(|| anyhow!("tarball required"))?;
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| anyhow!("tarball not base64"))?;
    let (dir, entry) = extract_package(&bytes, "auth")?;
    let code_file = request
        .get("code_file")
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_owned();
    let code_path = (!code_file.is_empty()).then(|| std::path::PathBuf::from(&code_file));
    let input = json!({
        "dir": dir.to_string_lossy(),
        "entry": entry.to_string_lossy(),
        "providerId": request.get("provider_id").and_then(Json::as_str).unwrap_or(""),
        "auth": Json::Null,
        "request": {
            "method_index": request.get("method_index").cloned().unwrap_or(Json::Null),
            "inputs": request.get("inputs").cloned().unwrap_or(Json::Null),
            "code_file": code_file,
        },
        "op": "auth",
    });
    let input_file = std::env::temp_dir().join(format!("gw-auth-in-{}.json", run_tag()));
    std::fs::write(&input_file, input.to_string()).context("write auth input")?;
    let script = std::env::temp_dir().join(format!("gw-auth-{}.mjs", run_tag()));
    std::fs::write(&script, CHATHOST_MJS).context("write auth runner")?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let mut reads: Vec<&std::path::Path> = vec![&dir, &script, &input_file];
    if let Some(path) = &code_path {
        reads.push(path);
    }
    let mut child = node_runner(&node, &reads, true)?
        .arg(&script)
        .arg(&input_file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| anyhow!("node runtime unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("node stdout unavailable"))?;
    let mut out = std::io::BufWriter::new(std::io::stdout());
    let deadline = Instant::now() + AUTH_TIMEOUT;
    let mut failed: Option<String> = None;
    let mut saw_any = false;
    for line in std::io::BufRead::lines(std::io::BufReader::new(stdout)) {
        if Instant::now() > deadline {
            failed = Some("sign-in timed out".to_owned());
            break;
        }
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        saw_any = true;
        let parsed: Option<Json> = serde_json::from_str(&line).ok();
        if let Some(value) = &parsed {
            if value.get("ok").and_then(Json::as_bool) == Some(false) {
                failed = Some(
                    value
                        .get("error")
                        .and_then(Json::as_str)
                        .unwrap_or("sign-in failed")
                        .to_owned(),
                );
                // The flow line may already have been forwarded; this closes it.
                writeln!(out, "{line}")?;
                out.flush()?;
                break;
            }
        }
        writeln!(out, "{line}")?;
        out.flush()?;
        let terminal = parsed.as_ref().is_some_and(|v| {
            v.get("status").and_then(Json::as_str) == Some("success")
                || v.get("status").and_then(Json::as_str) == Some("failed")
        });
        if terminal {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    cleanup(&[&script, &input_file], &dir);
    if let Some(why) = failed {
        return Err(anyhow!("{why}"));
    }
    ensure!(saw_any, "auth runner returned nothing");
    Ok(json!({"forwarded": true}))
}

fn cleanup(files: &[&std::path::Path], dir: &std::path::Path) {
    for f in files {
        let _ = std::fs::remove_file(f);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Run one package hook (usage/checkin/options/import/tools/middleware/search)
/// in the isolated Node runner and return its raw result object.
fn hook_request(request: &Json) -> Result<Json> {
    let encoded = request
        .get("tarball")
        .and_then(Json::as_str)
        .ok_or_else(|| anyhow!("tarball required"))?;
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| anyhow!("tarball not base64"))?;
    let (dir, entry) = extract_package(&bytes, "hook")?;
    // A package may publish several entry points for different hosts: its
    // `exports["."]` can be an OpenCode 2.x helper while the plugin factory is
    // `main`. Pass every candidate so the runner can try them in order.
    let manifest = std::fs::read_to_string(dir.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok());
    let entries: Vec<String> = entry::resolve_all(&dir, manifest.as_ref())
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let input = json!({
        "dir": dir.to_string_lossy(),
        "entry": entry.to_string_lossy(),
        "entries": entries,
        "providerId": request.get("provider_id").and_then(Json::as_str).unwrap_or(""),
        "auth": request.get("auth").cloned().unwrap_or(Json::Null),
        "request": request.get("request").cloned().unwrap_or(Json::Null),
        "op": request.get("op").and_then(Json::as_str).unwrap_or("usage"),
    });
    let input_file = std::env::temp_dir().join(format!("gw-hook-in-{}.json", run_tag()));
    std::fs::write(&input_file, input.to_string()).context("write hook input")?;
    let script = std::env::temp_dir().join(format!("gw-hook-{}.mjs", run_tag()));
    std::fs::write(&script, CHATHOST_MJS).context("write hook runner")?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let mut child = node_runner(&node, &[&dir, &script, &input_file], true)?
        .arg(&script)
        .arg(&input_file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| anyhow!("node runtime unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("node stdout unavailable"))?;
    // A hook that fails before printing anything used to surface as a bare
    // "hook runner invalid JSON", which hid the real cause (a denied read, a
    // missing entry point). Keep the runner's stderr, bounded, so the error
    // names what actually happened.
    let stderr = child.stderr.take();
    let (etx, erx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(stderr) = stderr {
            let mut reader = std::io::BufReader::new(stderr);
            let mut buf = [0u8; 4096];
            let mut total = 0usize;
            loop {
                match std::io::Read::read(&mut reader, &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        total += read;
                        if total > 8192 {
                            break;
                        }
                        text.push_str(&String::from_utf8_lossy(&buf[..read]));
                    }
                }
            }
        }
        let _ = etx.send(text);
    });
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line);
        let _ = tx.send(line);
    });
    let line = match rx.recv_timeout(METHODS_TIMEOUT) {
        Ok(line) => line,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            cleanup(&[&script, &input_file], &dir);
            return Err(anyhow!("hook timed out"));
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    cleanup(&[&script, &input_file], &dir);
    let said = erx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap_or_default();
    let hint = said
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_owned();
    let value: Json = serde_json::from_str(line.trim()).map_err(|_| {
        if hint.is_empty() {
            anyhow!("hook runner invalid JSON")
        } else {
            anyhow!("hook runner invalid JSON: {hint}")
        }
    })?;
    if value.get("ok").and_then(Json::as_bool) != Some(true) {
        return Err(anyhow!(
            "{}",
            value
                .get("error")
                .and_then(Json::as_str)
                .unwrap_or("hook failed")
        ));
    }
    Ok(value)
}

fn describe_base64(encoded: &str) -> Result<Provider> {
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| anyhow!("tarball is not base64"))?;
    ensure!(
        bytes.len() <= MAX_TARBALL_BYTES,
        "package tarball exceeds the limit"
    );
    let source = module_source(&bytes)?;
    describe_source(source)
}

fn module_source(bytes: &[u8]) -> Result<String> {
    ensure!(bytes.starts_with(&[0x1f, 0x8b]), "package is not gzip");
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    // Which file is the module comes from the package itself, not from this
    // loader: `src/index.js` and `magpie/index.mjs` are both real layouts.
    let wanted = entry::resolve_in_tarball(&mut archive)?;
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);
    for entry in archive.entries().context("tar entries")? {
        let mut entry = entry.context("tar entry")?;
        // GitHub's codeload tarballs start with a `pax_global_header`: commit
        // metadata, not a file. It has no path and no content.
        if entry.header().entry_type() == tar::EntryType::XGlobalHeader {
            continue;
        }
        let path = entry.path().context("tar path")?;
        let text = path.to_string_lossy();
        ensure!(
            !text.contains('\\') && !text.split('/').any(|part| part == ".."),
            "unsafe tar path"
        );
        if text == wanted {
            let mut source = Vec::new();
            entry
                .by_ref()
                .take(MAX_MODULE_BYTES + 1)
                .read_to_end(&mut source)
                .context("read module")?;
            ensure!(
                source.len() as u64 <= MAX_MODULE_BYTES,
                "module exceeds the limit"
            );
            return String::from_utf8(source).context("module is not UTF-8");
        }
    }
    Err(anyhow!("package module {wanted} missing"))
}

fn describe_source(source: String) -> Result<Provider> {
    let runtime = Runtime::new().context("QuickJS runtime")?;
    runtime.set_memory_limit(64 * 1024 * 1024);
    let started = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        started.elapsed() > Duration::from_secs(10)
    })));
    let context = Context::full(&runtime).context("QuickJS context")?;
    context.with(|ctx| {
        // No host capabilities in describe mode. `fetch` fails closed; process,
        // require and the filesystem were never installed.
        ctx.eval::<(), _>(
            r#"
            globalThis.fetch = () => { throw new Error("host fetch is disabled in describe mode") };
            globalThis.AbortSignal = { timeout: () => ({ aborted: false }) };
            "#,
        )
        .context("host stubs")?;
        ensure!(
            ctx.eval::<bool, _>("typeof process === 'undefined'")
                .unwrap_or(false),
            "process leaked into the context"
        );
        ensure!(
            ctx.eval::<bool, _>("typeof require === 'undefined'")
                .unwrap_or(false),
            "require leaked into the context"
        );

        let module = Module::declare(ctx.clone(), "index.mjs", source).context("declare module")?;
        let (module, promise) = module.eval().context("evaluate module")?;
        promise.finish::<()>().context("module promise")?;
        let namespace = module.namespace().context("module namespace")?;
        let mut factory: Option<Function> = None;
        for key in namespace
            .keys::<std::string::String>()
            .filter_map(Result::ok)
        {
            if key.starts_with('_') {
                continue;
            }
            if let Ok(function) = namespace.get::<_, Function>(&key) {
                factory = Some(function);
                break;
            }
        }
        let factory = factory.ok_or_else(|| anyhow!("package exports no plugin function"))?;
        let plugin: Object = factory
            .call::<_, Promise>(())
            .context("call plugin factory")?
            .finish()
            .context("plugin promise")?;

        let config: Function = plugin
            .get("config")
            .map_err(|_| anyhow!("plugin has no config hook"))?;
        let cfg: Object = ctx.eval("({})").context("config object")?;
        config
            .call::<_, Promise>((cfg.clone(),))
            .context("call config")?
            .finish::<()>()
            .context("config promise")?;
        let providers: Object = cfg
            .get("provider")
            .map_err(|_| anyhow!("config produced no provider object"))?;
        let mut chosen: Option<(String, Object)> = None;
        for key in providers
            .keys::<std::string::String>()
            .filter_map(Result::ok)
        {
            if let Ok(value) = providers.get::<_, Object>(&key) {
                let base = string_field(&value, &["api", "baseURL", "base_url"]);
                if base.is_some() && value.get::<_, Object>("models").is_ok() {
                    chosen = Some((key, value));
                    break;
                }
            }
        }
        let (id, provider) = chosen.ok_or_else(|| anyhow!("config has no usable provider"))?;
        let name = string_field(&provider, &["name"]).unwrap_or_else(|| id.clone());
        let base_url = string_field(&provider, &["api", "baseURL", "base_url"])
            .ok_or_else(|| anyhow!("provider has no base URL"))?;
        let models_obj: Object = provider.get("models").context("provider models")?;
        let provider_npm = string_field(&provider, &["npm"]);
        let mut models = Vec::new();
        for model_id in models_obj
            .keys::<std::string::String>()
            .filter_map(Result::ok)
        {
            if models.len() >= MAX_MODELS {
                return Err(anyhow!("too many models"));
            }
            let row: Object = models_obj.get(&model_id).context("model row")?;
            models.push(model_row(&model_id, &row, provider_npm.as_deref()));
        }
        ensure!(!models.is_empty(), "provider declared no models");
        Ok(Provider {
            id,
            name,
            base_url,
            models,
        })
    })
}

fn string_field(object: &Object<'_>, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        object
            .get::<_, String>(*name)
            .ok()
            .filter(|value| !value.trim().is_empty())
    })
}

fn number_field(object: &Object<'_>, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| {
        object
            .get::<_, f64>(*name)
            .ok()
            .filter(|value| *value >= 0.0 && *value <= u64::MAX as f64)
            .map(|value| value as u64)
    })
}

fn model_row(id: &str, row: &Object<'_>, provider_npm: Option<&str>) -> Model {
    let name = string_field(row, &["name"]).unwrap_or_else(|| id.to_owned());
    let limit: Option<Object> = row.get("limit").ok();
    let context_window = limit
        .as_ref()
        .and_then(|limit| number_field(limit, &["context"]))
        .or_else(|| number_field(row, &["context_window", "context_length"]));
    let max_output_tokens = limit
        .as_ref()
        .and_then(|limit| number_field(limit, &["output"]))
        .or_else(|| number_field(row, &["max_output_tokens"]));
    let reasoning = row.get::<_, bool>("reasoning").unwrap_or(false);
    let modalities = modalities(row);
    // A model may name its own API package; otherwise the provider's applies.
    let model_npm = row
        .get::<_, Object>("api")
        .ok()
        .and_then(|api| string_field(&api, &["npm"]));
    let wire = wire_for_npm(model_npm.as_deref().or(provider_npm));
    Model {
        id: id.to_owned(),
        name,
        context_window,
        max_output_tokens,
        modalities,
        reasoning,
        wire,
    }
}

/// The wire protocol named by an AI SDK package. Only Anthropic differs from the
/// gateway's default today; an unknown or OpenAI-compatible package keeps `None`
/// so the outbound shape cannot change by accident.
fn wire_for_npm(npm: Option<&str>) -> Option<String> {
    match npm {
        Some(name) if name.starts_with("@ai-sdk/anthropic") => Some("anthropic".to_owned()),
        _ => None,
    }
}

fn modalities(row: &Object<'_>) -> Vec<String> {
    let modalities: Option<Object> = row.get("modalities").ok();
    let mut values: Vec<String> = modalities
        .as_ref()
        .and_then(|modalities| modalities.get::<_, Vec<String>>("input").ok())
        .unwrap_or_default();
    values.sort();
    values.dedup();
    if values.is_empty() {
        values.push("text".into());
    }
    values
}

#[cfg(test)]
mod tests {
    use super::wire_for_npm;

    /// Only the Anthropic SDK changes the outbound shape; everything else keeps
    /// the OpenAI-compatible default, including an unknown package name.
    #[test]
    fn only_the_anthropic_sdk_selects_the_messages_wire() {
        assert_eq!(
            wire_for_npm(Some("@ai-sdk/anthropic")).as_deref(),
            Some("anthropic")
        );
        assert_eq!(
            wire_for_npm(Some("@ai-sdk/anthropic@1.2.3")).as_deref(),
            Some("anthropic")
        );
        assert_eq!(wire_for_npm(Some("@ai-sdk/openai-compatible")), None);
        assert_eq!(wire_for_npm(Some("unknown")), None);
        assert_eq!(wire_for_npm(None), None);
    }
}
