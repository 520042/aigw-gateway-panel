//! Community page plugins: a sandboxed frame and the bridge it talks through.
//!
//! A page package declares `magpie.page` (`{title, file, icon}`) and
//! `permissions` — the reads it makes. The page is plain HTML/CSS/JS in the
//! package's own files; it runs in an iframe with no network of its own and
//! talks to the console only through `_magpie/bridge.js`, which relays to this
//! module over `postMessage`.
//!
//! Two things are deliberately narrow:
//!
//!   * **A page gets a token, not the admin token.** Opening a page mints a
//!     random token bound to that one package with a short life. The frame's
//!     URLs carry it, so an iframe (which cannot send `x-gateway-admin`) still
//!     loads; the token grants nothing but that package's page files and its
//!     declared reads.
//!   * **A read is checked against `permissions`.** A page that declares
//!     `["usage"]` cannot read providers, and a page that declares nothing can
//!     read nothing. An unknown read is an error that names it, never empty data.

use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use gateway_domain::now_ms;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// How long an opened page may keep loading its own files and reading.
const SESSION_TTL_MS: u64 = 30 * 60 * 1000;
/// The most a page may read in one answer, so one page cannot pull the ledger.
const MAX_ROWS: usize = 200;
/// How long a package's own service gets to start listening.
const SERVICE_START_MS: u64 = 15_000;
/// The slots a panel may ask for, as the reference spells them. `agents` names
/// magpie's own Agents page; this console does not draw one, so a panel that
/// asks for it is listed but not mounted — never placed somewhere else and
/// called supported.
const PANEL_SLOTS: [&str; 4] = ["agents", "usage", "settings", "provider"];
/// The reference's caps: a package has at most eight panels and eight items.
const MAX_PANELS: usize = 8;
const MAX_ACTIONS: usize = 8;
/// Page ids a package may take the place of. `sessions` and `library` are the
/// reference's own pages and have no counterpart here.
const REPLACEABLE_PAGES: [&str; 4] = ["usage", "routing", "sessions", "library"];

struct Session {
    package_id: String,
    expires_at: u64,
}

fn sessions() -> &'static Mutex<HashMap<String, Session>> {
    static SESSIONS: OnceLock<Mutex<HashMap<String, Session>>> = OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Child processes started for page services, keyed by the session token.
fn services() -> &'static Mutex<HashMap<String, std::process::Child>> {
    static SERVICES: OnceLock<Mutex<HashMap<String, std::process::Child>>> = OnceLock::new();
    SERVICES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn random_token() -> String {
    // 32 hex characters. It is not the admin token: it grants one package's page
    // files and its declared reads, for half an hour.
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut bytes = [0u8; 16];
    let mut filled = false;
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        filled = file.read_exact(&mut bytes).is_ok();
    }
    if !filled {
        // Windows has no /dev/urandom. Mix the clock (nanoseconds, not
        // milliseconds), the process id, a per-call counter and the stack
        // address: a millisecond-only mix made two tokens in the same
        // millisecond identical, which a test caught.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap_or_else(|_| now_ms());
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id() as u64;
        let addr = &bytes as *const _ as usize as u64;
        let mut state =
            nanos ^ counter.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ pid.rotate_left(17) ^ addr;
        for byte in bytes.iter_mut() {
            // xorshift64*, so one mixed seed spreads over the whole token.
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            *byte = (state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8;
        }
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn drop_expired() {
    let now = now_ms();
    let expired: Vec<String> = {
        let Ok(mut sessions) = sessions().lock() else {
            return;
        };
        let expired = sessions
            .iter()
            .filter(|(_, session)| session.expires_at <= now)
            .map(|(token, _)| token.clone())
            .collect();
        sessions.retain(|_, session| session.expires_at > now);
        expired
    };
    // A page that is gone must not leave its service behind.
    if expired.is_empty() {
        return;
    }
    if let Ok(mut services) = services().lock() {
        for token in expired {
            if let Some(mut child) = services.remove(&token) {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

fn session_package(token: &str) -> Option<String> {
    drop_expired();
    sessions()
        .lock()
        .ok()?
        .get(token)
        .map(|session| session.package_id.clone())
}

/// The page a package declares: its entry file, title, icon and permissions.
fn page_declaration(manifest: &Value) -> Option<Value> {
    let page = manifest.get("magpie")?.get("page")?;
    let file = page
        .get("file")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|file| !file.is_empty())?
        .to_owned();
    // The reference declares permissions at the top level of package.json
    // (`"permissions": [...]` beside `magpie`); this gateway used to read them
    // from inside `magpie`. The union is accepted, so a package written for
    // either layout grants what it declares.
    let mut permissions: Vec<String> = Vec::new();
    for list in [
        manifest.get("permissions"),
        manifest
            .get("magpie")
            .and_then(|magpie| magpie.get("permissions")),
    ] {
        let Some(items) = list.and_then(Value::as_array) else {
            continue;
        };
        for item in items.iter().filter_map(Value::as_str) {
            let item = item.trim();
            // Declaration order is kept (the console lists them as written);
            // duplicates across the two locations collapse.
            if !item.is_empty() && !permissions.iter().any(|known| known == item) {
                permissions.push(item.to_owned());
            }
        }
    }
    Some(json!({
        "file": file,
        "title": page.get("title").cloned().unwrap_or(Value::Null),
        "icon": page.get("icon").cloned().unwrap_or(Value::Null),
        "permissions": permissions,
        // A page may bring its own local service, which the frame navigates to
        // instead of loading static files. `port` is the default and `option` is
        // the name the package reads it from.
        "service": page.get("service").cloned().unwrap_or(Value::Null),
        // A page may stand where one of the console's own pages stood. The
        // reference's `sessions` and `library` have no counterpart here; the
        // console maps what it has and says so for the rest.
        "replaces": page
            .get("replaces")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| REPLACEABLE_PAGES.contains(name))
            .map(str::to_owned)
            .unwrap_or_default(),
    }))
}

/// A file a package declares: relative to the package, never escaping it.
fn declared_file(value: Option<&Value>) -> Option<String> {
    let file = value?.as_str()?.trim().trim_start_matches("./");
    if file.is_empty()
        || file.starts_with('/')
        || file
            .split(['/', '\\'])
            .any(|part| part.is_empty() || part == "..")
    {
        return None;
    }
    Some(file.to_owned())
}

/// The panels a package adds to the console's own pages (`magpie.panels`).
///
/// Each is a small page of its own with the same bridge and permissions. An
/// entry that names an unknown slot, escapes the package or has no file is
/// dropped: the console cannot mount it, and saying so in an install log is
/// more honest than a card that fails when opened.
fn panels_declaration(manifest: &Value) -> Vec<Value> {
    let Some(items) = manifest
        .get("magpie")
        .and_then(|magpie| magpie.get("panels"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut panels = Vec::new();
    for item in items {
        if panels.len() >= MAX_PANELS {
            break;
        }
        let Some(slot) = item.get("slot").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if !PANEL_SLOTS.contains(&slot) {
            continue;
        }
        let Some(file) = declared_file(item.get("file")) else {
            continue;
        };
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty());
        panels.push(json!({
            "slot": slot,
            "file": file,
            "title": title,
        }));
    }
    panels
}

/// An action id, in the reference's alphabet: lower-case letters, digits and
/// dashes, up to 40.
fn action_id(value: &Value) -> Option<String> {
    let id = value.as_str()?.trim();
    if id.is_empty()
        || id.len() > 40
        || !id
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        return None;
    }
    Some(id.to_owned())
}

/// The menu items a page adds to provider and agent rows (`actions`).
///
/// The reference keeps them beside `page`; packages in the wild write both at
/// the top level and under `magpie`, as they do with `permissions`, so the two
/// are united in declaration order. A package without a page adds none.
fn actions_declaration(manifest: &Value) -> Vec<Value> {
    let mut actions: Vec<Value> = Vec::new();
    for list in [
        manifest
            .get("magpie")
            .and_then(|magpie| magpie.get("actions")),
        manifest.get("actions"),
    ] {
        let Some(items) = list.and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            if actions.len() >= MAX_ACTIONS {
                break;
            }
            let Some(id) = action_id(item.get("id").unwrap_or(&Value::Null)) else {
                continue;
            };
            let Some(menu) = item.get("menu").and_then(Value::as_str) else {
                continue;
            };
            if !matches!(menu, "provider" | "agent")
                || actions.iter().any(|known| known["id"] == id)
            {
                continue;
            }
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|title| !title.is_empty());
            let mut titles = serde_json::Map::new();
            if let Some(map) = item.get("titles").and_then(Value::as_object) {
                for (lang, text) in map {
                    let Some(text) = text.as_str().map(str::trim) else {
                        continue;
                    };
                    if lang.len() <= 12 && !text.is_empty() && text.len() <= 60 {
                        titles.insert(lang.clone(), Value::String(text.to_owned()));
                    }
                }
            }
            actions.push(json!({
                "id": id,
                "menu": menu,
                "title": title,
                "titles": titles,
            }));
        }
    }
    actions
}

/// The package's own `package.json` — the declaration, not our stored summary.
fn raw_manifest(
    state: &GatewayContext,
    record: &gateway_storage::packages::InstalledPackage,
) -> Value {
    state
        .data_dir
        .as_deref()
        .map(|dir| crate::materialize::package_dir(dir, &record.id).join("package.json"))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| serde_json::from_str(&record.manifest).unwrap_or(Value::Null))
}

/// The runner that starts a package's own service.
///
/// magpie's contract: the module's default export (or any export) is an object
/// with `server(input, options)`; calling it serves on 127.0.0.1 and the page
/// navigates its frame there. The service guards itself (Host/Origin, and a
/// token if it wants one), so this runner grants no authority of its own — it
/// only starts the module the operator installed and reports whether it came up.
const SERVICE_RUNNER_JS: &str = r#"import { pathToFileURL } from "node:url";
import { join } from "node:path";
const [dir, entry, portText, optionsText] = process.argv.slice(2);
const port = Number(portText);
let options = {};
try { options = JSON.parse(optionsText || "{}"); } catch { options = {}; }
options.port = port;
const say = (line) => { try { console.log(line); } catch {} };
try {
  const ns = await import(pathToFileURL(join(dir, entry)).href);
  const candidates = [ns.default, ...Object.values(ns)];
  const holder = candidates.find((v) => v && typeof v === "object" && typeof v.server === "function");
  if (!holder) { say("NO_SERVER_EXPORT"); process.exit(2); }
  // magpie passes the host's own directory as `input.directory`; packages use it
  // as their writable home (token-widget refuses to start without it). The
  // materialised package directory is the equivalent here.
  await holder.server({ directory: dir }, options);
  say("SERVER_READY " + port);
} catch (error) {
  say("SERVER_FAILED " + String((error && error.message) || error).slice(0, 300));
  process.exit(3);
}
// The service's own listener keeps the loop alive; this is a belt for a service
// that answers through something else.
setInterval(() => {}, 1 << 30);
// Windows does not end children with their parent, so a gateway that is killed
// used to leave these services behind on their ports. Poll for the parent and
// leave when it is gone.
const parentPid = Number(process.env.GW_PAGE_PARENT || process.ppid);
if (Number.isFinite(parentPid) && parentPid > 0) {
  setInterval(() => {
    try { process.kill(parentPid, 0); } catch { process.exit(0); }
  }, 5000).unref();
}
"#;

/// The service a page declares: its default port and the option name it reads.
fn service_spec(page: &Value) -> Option<(u16, String)> {
    let service = page.get("service")?;
    let port = service
        .get("port")
        .and_then(Value::as_u64)
        .filter(|port| *port > 0 && *port <= 65535)? as u16;
    let option = service
        .get("option")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|option| !option.is_empty())
        .unwrap_or("port")
        .to_owned();
    Some((port, option))
}

/// Start the package's service and wait until it answers on loopback.
///
/// The declared port is tried first; if the service does not come up (the port
/// is taken, or it only listens on what it was given) it is retried on a port
/// this call picked, which is passed through the option name the package reads.
fn start_service(
    dir: &std::path::Path,
    entry: &str,
    option: &str,
    declared_port: u16,
    options: &Value,
) -> Result<(u16, std::process::Child), ApiError> {
    let mut last_error: Option<String> = None;
    for port in [declared_port, free_port()?] {
        let mut options = options.clone();
        if !options.is_object() {
            options = json!({});
        }
        options[option] = json!(port);
        match spawn_service(dir, entry, port, &options) {
            Ok(child) => {
                if let Some(child) = wait_listening(port, child) {
                    return Ok((port, child));
                }
                last_error = Some(service_log_tail(port));
            }
            Err(error) => last_error = Some(error.body.error.message.clone()),
        }
    }
    Err(
        ApiError::new(502, "PAGE_SERVICE_UNAVAILABLE").detail(&last_error.unwrap_or_else(|| {
            "the package's page service did not start listening on loopback".to_owned()
        })),
    )
}

fn service_log_path(port: u16) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("gw-page-service-{port}.log"))
}

/// The last interesting lines a failing service wrote.
fn service_log_tail(port: u16) -> String {
    let Ok(text) = std::fs::read_to_string(service_log_path(port)) else {
        return "the page service said nothing".to_owned();
    };
    let mut lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| !line.starts_with("(node:"))
        .filter(|line| !line.starts_with("Node.js v"))
        .filter(|line| !line.starts_with("(Use `node --trace-warnings"))
        .collect();
    if lines.is_empty() {
        return "the page service said nothing".to_owned();
    }
    // The error is usually at the end; keep the last two lines.
    let start = lines.len().saturating_sub(2);
    lines.drain(..start);
    lines.join(" ").chars().take(300).collect()
}

fn free_port() -> Result<u16, ApiError> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|_| ApiError::new(500, "PAGE_SERVICE_UNAVAILABLE"))?;
    let port = listener
        .local_addr()
        .map_err(|_| ApiError::new(500, "PAGE_SERVICE_UNAVAILABLE"))?
        .port();
    drop(listener);
    Ok(port)
}

fn spawn_service(
    dir: &std::path::Path,
    entry: &str,
    port: u16,
    options: &Value,
) -> Result<std::process::Child, ApiError> {
    let script = std::env::temp_dir().join(format!("gw-page-service-{port}-{}.mjs", now_ms()));
    std::fs::write(&script, SERVICE_RUNNER_JS)
        .map_err(|_| ApiError::new(500, "PAGE_SERVICE_UNAVAILABLE"))?;
    let node = std::env::var("GATEWAY_NODE").unwrap_or_else(|_| "node".to_owned());
    let log_path = service_log_path(port);
    let log = std::fs::File::create(&log_path)
        .map_err(|_| ApiError::new(500, "PAGE_SERVICE_UNAVAILABLE"))?;
    let mut command = std::process::Command::new(&node);
    // A page service needs a socket. Reads stay inside the package; Node's
    // permission model is used where it exists, and is absent on older Nodes.
    if let Some(flag) = node_permission_flag(&node) {
        command.arg(flag);
        // A page service inspects the machine it manages — token-widget looks for
        // `tailscale` in the user's AppData, baohe looks for a client install.
        // Reads are therefore open, as they are in magpie's host; writes stay
        // confined to the package's own directory, which is the part that could
        // damage anything.
        command.arg("--allow-fs-read=*");
        command.arg(format!("--allow-fs-read={}", script.display()));
        // A page service keeps its own state beside the package, as magpie's
        // plugin-work folder does. Each flag is probed first: `--allow-net` and
        // `--allow-fs-write` do not exist on every Node this gateway supports,
        // and an unknown flag makes node exit before it imports anything.
        let write_flag = format!("--allow-fs-write={}", dir.display());
        if node_flag_supported(&node, &write_flag) {
            command.arg(&write_flag);
        }
        if node_flag_supported(&node, "--allow-net") {
            command.arg("--allow-net");
        }
    }
    command
        .arg(&script)
        .arg(dir)
        .arg(entry)
        .arg(port.to_string())
        .arg(options.to_string())
        .env("GW_PAGE_PARENT", std::process::id().to_string())
        .stdin(std::process::Stdio::null())
        // Kept, not discarded: when a service refuses to start, its own words
        // are the only explanation the operator can act on.
        .stdout(std::process::Stdio::from(
            log.try_clone()
                .map_err(|_| ApiError::new(500, "PAGE_SERVICE_UNAVAILABLE"))?,
        ))
        .stderr(std::process::Stdio::from(log))
        .spawn()
        .map_err(|_| {
            ApiError::new(500, "PAGE_SERVICE_UNAVAILABLE")
                .detail("the node runtime could not be started for the page service")
        })
}

/// Whether this Node accepts a permission flag, probed once per flag.
fn node_flag_supported(node: &str, flag: &str) -> bool {
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = format!("{node}|{flag}");
    if let Ok(cache) = cache.lock() {
        if let Some(known) = cache.get(&key) {
            return *known;
        }
    }
    // `--allow-net` and `--allow-fs-write` are only accepted together with the
    // permission flag; probing them alone reports them as unsupported.
    let Some(permission) = node_permission_flag(node) else {
        return false;
    };
    let supported = std::process::Command::new(node)
        .arg(permission)
        .arg(flag)
        .arg("--eval")
        .arg("0")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if let Ok(mut cache) = cache.lock() {
        cache.insert(key, supported);
    }
    supported
}

fn node_permission_flag(node: &str) -> Option<&'static str> {
    for flag in ["--permission", "--experimental-permission"] {
        let ok = std::process::Command::new(node)
            .arg(flag)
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
}

/// Wait for the service to accept a connection, and keep the child if it does.
fn wait_listening(port: u16, mut child: std::process::Child) -> Option<std::process::Child> {
    let deadline = now_ms() + SERVICE_START_MS;
    while now_ms() < deadline {
        if std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            std::time::Duration::from_millis(300),
        )
        .is_ok()
        {
            return Some(child);
        }
        if matches!(child.try_wait(), Ok(Some(_))) {
            // It exited before listening: no point waiting out the deadline.
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct OpenInput {
    /// Which declared file to load: the page's own entry, or one of its panels.
    /// Absent means the page's entry.
    pub file: Option<String>,
}

/// `POST /api/v1/market/packages/{id}/page/open` — mint a frame session.
pub async fn open(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<OpenInput>,
) -> Result<Json<Value>, ApiError> {
    let record = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_FOUND"))?;
    if !record.active {
        return Err(ApiError::new(409, "PACKAGE_NOT_ENABLED")
            .detail("enable the package before opening its page"));
    }
    // The stored manifest is our summary; the page declaration is the package's
    // own, so read it from the materialised `package.json` when it is there.
    let raw = raw_manifest(&state, &record);
    let page = page_declaration(&raw).ok_or_else(|| {
        ApiError::new(404, "PACKAGE_HAS_NO_PAGE").detail("this package declares no page")
    })?;
    // A panel is a page of its own in the same package; opening one is the same
    // session, pointed at the panel's file. Only declared files may be opened:
    // the frame is not a file browser and the token must not widen to one.
    let page_file = page
        .get("file")
        .and_then(Value::as_str)
        .map(|file| file.trim_start_matches("./").to_owned())
        .unwrap_or_else(|| "index.html".to_owned());
    let file = match input
        .file
        .as_deref()
        .map(str::trim)
        .filter(|file| !file.is_empty())
    {
        Some(requested) => {
            let requested =
                declared_file(Some(&Value::String(requested.to_owned()))).ok_or_else(|| {
                    ApiError::new(400, "PAGE_FILE_INVALID")
                        .detail("a page file is relative to the package and cannot leave it")
                })?;
            let declared = requested == page_file
                || panels_declaration(&raw)
                    .iter()
                    .any(|panel| panel["file"].as_str() == Some(requested.as_str()));
            if !declared {
                return Err(ApiError::new(404, "PAGE_FILE_NOT_DECLARED")
                    .detail("the package declares no page or panel at that file"));
            }
            requested
        }
        None => page_file.clone(),
    };
    let token = random_token();
    let base = format!("/pkg-page/{}/{}", record.id, token);
    // A package that ships a service gets its frame pointed at the service; the
    // service is its own UI, and it guards itself (Host/Origin, and its own token
    // if it wants one). Everything else loads the package's static files here.
    // A panel is always a static file: the service is the page's, not a panel's.
    let mut service_port = None;
    let mut started_child: Option<std::process::Child> = None;
    let mut frame_url = format!("{base}/{file}");
    let mut service_error: Option<String> = None;
    if file == page_file {
        if let Some((declared_port, option)) = service_spec(&page) {
            let dir = state
                .data_dir
                .as_deref()
                .map(|root| crate::materialize::package_dir(root, &record.id))
                .ok_or_else(|| ApiError::new(409, "PAGE_NOT_MATERIALISED"))?;
            match module_entry(&raw) {
                Some(entry) => {
                    let options = raw
                        .get("magpie")
                        .and_then(|magpie| magpie.get("options"))
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    let started = tokio::task::spawn_blocking({
                        let dir = dir.clone();
                        let entry = entry.clone();
                        let option = option.clone();
                        move || start_service(&dir, &entry, &option, declared_port, &options)
                    })
                    .await
                    .map_err(|_| ApiError::new(500, "PAGE_SERVICE_UNAVAILABLE"))?;
                    match started {
                        Ok((port, child)) => {
                            service_port = Some(port);
                            started_child = Some(child);
                            frame_url = format!("http://127.0.0.1:{port}/");
                        }
                        Err(error) => {
                            // A page whose service will not start still opens, and
                            // says why: blanking the panel would hide the reason.
                            service_error = Some(error.body.error.message.clone());
                        }
                    }
                }
                None => service_error = Some("the package's service module is missing".to_owned()),
            }
        }
    }
    let expires_at = now_ms() + SESSION_TTL_MS;
    sessions()
        .lock()
        .map_err(|_| ApiError::new(500, "PAGE_SESSION_UNAVAILABLE"))?
        .insert(
            token.clone(),
            Session {
                package_id: record.id.clone(),
                expires_at,
            },
        );
    if let (Some(port), Some(child)) = (service_port, started_child) {
        let _ = port;
        // The child is registered under this token so expiry can end it.
        if let Ok(mut services) = services().lock() {
            services.insert(token.clone(), child);
        }
    }
    Ok(Json(json!({
        "token": token,
        "expires_at": expires_at,
        "page": page,
        "base": base,
        "frame_url": frame_url,
        "service_port": service_port,
        "service_error": service_error,
    })))
}

/// `GET /api/v1/market/panels` — the panels every enabled package adds to the
/// console's own pages. One answer for every slot: the console filters, and a
/// page opened later cannot change what was already declared (the declaration
/// is the installed `package.json`).
pub async fn panels(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let mut panels: Vec<Value> = Vec::new();
    let mut pages: Vec<Value> = Vec::new();
    // Every enabled page package, with or without a `replaces`: the console's
    // sidebar lists these as clickable pages (the reference puts a plugin's
    // page under Plugins in the sidebar). `pages` below stays the subset that
    // takes a built-in's place, so the two lists answer different questions.
    let mut entries: Vec<Value> = Vec::new();
    for record in state
        .store
        .installed_packages()
        .map_err(ApiError::storage)?
    {
        if !record.active {
            continue;
        }
        let raw = raw_manifest(&state, &record);
        let Some(page) = page_declaration(&raw) else {
            continue;
        };
        let replaces = page["replaces"]
            .as_str()
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        entries.push(json!({
            "package_id": record.id,
            "package": record.package,
            "name": raw.get("name").and_then(Value::as_str).unwrap_or(record.package.as_str()),
            "title": page["title"].clone(),
            "icon": page["icon"].clone(),
            "replaces": replaces,
            "permissions": page["permissions"].clone(),
        }));
        // A page that takes a built-in's place is listed even when it declares
        // no panels: the console needs to route its tab somewhere.
        if let Some(name) = replaces {
            pages.push(json!({
                "package_id": record.id,
                "package": record.package,
                "name": raw.get("name").and_then(Value::as_str).unwrap_or(record.package.as_str()),
                "title": page["title"].clone(),
                "replaces": name,
                "permissions": page["permissions"].clone(),
            }));
        }
        for panel in panels_declaration(&raw) {
            panels.push(json!({
                "package_id": record.id,
                "package": record.package,
                "name": raw.get("name").and_then(Value::as_str).unwrap_or(record.package.as_str()),
                "title": panel["title"].clone(),
                "slot": panel["slot"].clone(),
                "file": panel["file"].clone(),
                "permissions": page["permissions"].clone(),
            }));
        }
    }
    Ok(Json(
        json!({ "panels": panels, "pages": pages, "entries": entries }),
    ))
}

/// `GET /api/v1/market/actions` — the menu items enabled pages add to provider
/// and agent rows. The console asks once and keeps them by menu.
pub async fn actions(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let mut actions: Vec<Value> = Vec::new();
    for record in state
        .store
        .installed_packages()
        .map_err(ApiError::storage)?
    {
        if !record.active {
            continue;
        }
        let raw = raw_manifest(&state, &record);
        let Some(page) = page_declaration(&raw) else {
            continue;
        };
        for action in actions_declaration(&raw) {
            actions.push(json!({
                "package_id": record.id,
                "package": record.package,
                "name": raw.get("name").and_then(Value::as_str).unwrap_or(record.package.as_str()),
                "page_title": page["title"].clone(),
                "id": action["id"].clone(),
                "menu": action["menu"].clone(),
                "title": action["title"].clone(),
                "titles": action["titles"].clone(),
            }));
        }
    }
    Ok(Json(json!({ "actions": actions })))
}

/// `GET /pkg-page/{id}/{token}/options` — the options this page and its hooks
/// share. The reference keeps one store per plugin; a page that writes it must
/// see the middleware read the next write, not a copy kept in the console.
pub async fn page_options(
    State(state): State<GatewayContext>,
    Path((id, token)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let package_id =
        session_package(&token).ok_or_else(|| ApiError::new(401, "PAGE_SESSION_EXPIRED"))?;
    if package_id != id {
        return Err(ApiError::new(403, "PAGE_SESSION_MISMATCH"));
    }
    Ok(Json(
        json!({ "options": crate::packages::effective_options(&state, &package_id) }),
    ))
}

/// `PUT /pkg-page/{id}/{token}/options` — save what the page set.
pub async fn save_page_options(
    State(state): State<GatewayContext>,
    Path((id, token)): Path<(String, String)>,
    Json(value): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let package_id =
        session_package(&token).ok_or_else(|| ApiError::new(401, "PAGE_SESSION_EXPIRED"))?;
    if package_id != id {
        return Err(ApiError::new(403, "PAGE_SESSION_MISMATCH"));
    }
    if !value.is_object() && !value.is_null() {
        return Err(ApiError::new(400, "PAGE_OPTIONS_NOT_OBJECT")
            .detail("options is a JSON object; null clears the page's override"));
    }
    if value.to_string().len() > 16 * 1024 {
        return Err(ApiError::new(422, "PAGE_OPTIONS_TOO_LARGE")
            .detail("options must serialize to at most 16 KiB"));
    }
    if value.is_null() {
        state
            .store
            .clear_package_options(&package_id)
            .map_err(ApiError::storage)?;
    } else {
        state
            .store
            .save_package_options(&package_id, &value, now_ms())
            .map_err(ApiError::storage)?;
    }
    Ok(Json(
        json!({ "options": crate::packages::effective_options(&state, &package_id) }),
    ))
}

/// The module a package names, using the same order the loader does.
fn module_entry(manifest: &Value) -> Option<String> {
    let from_exports = manifest.get("exports").and_then(|exports| match exports {
        Value::String(path) => Some(path.clone()),
        Value::Object(map) => {
            let chosen = map.get(".").or_else(|| {
                ["import", "default", "node"]
                    .into_iter()
                    .find_map(|key| map.get(key))
            })?;
            match chosen {
                Value::String(path) => Some(path.clone()),
                Value::Object(inner) => ["import", "default", "node"]
                    .into_iter()
                    .find_map(|key| inner.get(key).and_then(Value::as_str).map(str::to_owned)),
                _ => None,
            }
        }
        _ => None,
    });
    let from_main = manifest
        .get("main")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let from_hook = manifest.get("magpie").and_then(|magpie| {
        ["agent", "middleware", "tools", "search", "routing"]
            .into_iter()
            .find_map(|hook| magpie.get(hook).and_then(Value::as_str).map(str::to_owned))
    });
    from_exports
        .or(from_main)
        .or(from_hook)
        .map(|path| path.trim().trim_start_matches("./").to_owned())
        .filter(|path| !path.is_empty())
}

/// `GET /pkg-page/{id}/{token}/*path` — one file of the page.
pub async fn file(
    State(state): State<GatewayContext>,
    Path((id, token, path)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    let package_id =
        session_package(&token).ok_or_else(|| ApiError::new(401, "PAGE_SESSION_EXPIRED"))?;
    if package_id != id {
        return Err(ApiError::new(403, "PAGE_SESSION_MISMATCH"));
    }
    let dir = state
        .data_dir
        .as_deref()
        .map(|root| crate::materialize::package_dir(root, &id))
        .ok_or_else(|| ApiError::new(409, "PAGE_NOT_MATERIALISED"))?;
    let relative = path.trim_start_matches('/');
    if relative.is_empty()
        || relative
            .split('/')
            .any(|part| part == ".." || part.is_empty())
    {
        return Err(ApiError::new(400, "PAGE_PATH_INVALID"));
    }
    // A page references `_magpie/bridge.js` relative to its own directory, so the
    // request arrives as `page/_magpie/bridge.js`. The bridge is ours, never the
    // package's: answering it at any depth keeps a page from shipping its own.
    if relative.ends_with("_magpie/bridge.js") {
        return Ok((
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            BRIDGE_JS,
        )
            .into_response());
    }
    let target = dir.join(relative);
    let bytes = std::fs::read(&target).map_err(|_| ApiError::new(404, "PAGE_FILE_MISSING"))?;
    let content_type = match relative.rsplit('.').next() {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        _ => "application/octet-stream",
    };
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            // No network of its own, no inline script, no framing by anyone but
            // this console. A page's reads go through the bridge, which is a
            // same-frame message, not a fetch.
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
                 img-src 'self' data:; font-src 'self'; connect-src 'none'; \
                 frame-ancestors 'self'; base-uri 'none'; form-action 'none'",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}

/// `POST /pkg-page/{id}/{token}/read` — one declared read.
pub async fn read(
    State(state): State<GatewayContext>,
    Path((id, token)): Path<(String, String)>,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let package_id =
        session_package(&token).ok_or_else(|| ApiError::new(401, "PAGE_SESSION_EXPIRED"))?;
    if package_id != id {
        return Err(ApiError::new(403, "PAGE_SESSION_MISMATCH"));
    }
    let name = input
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| ApiError::new(400, "PAGE_READ_NAME_REQUIRED"))?;

    let record = state
        .store
        .installed_package(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_FOUND"))?;
    let raw = state
        .data_dir
        .as_deref()
        .map(|dir| crate::materialize::package_dir(dir, &record.id).join("package.json"))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| serde_json::from_str(&record.manifest).unwrap_or(Value::Null));
    let page = page_declaration(&raw).ok_or_else(|| ApiError::new(404, "PACKAGE_HAS_NO_PAGE"))?;
    let granted: Vec<String> = page
        .get("permissions")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    // The reference names its reads `usage:summary` and `providers:list`; a page
    // written for it declares exactly those permissions. Accept both spellings so
    // a page need not be rewritten for this gateway, and gate each on its own
    // permission (never on the other spelling's).
    let (base, mode) = match name {
        "usage:summary" => ("usage", "summary"),
        // One local calendar day's spend, in the shape community pages read it:
        // `{date, from, cost, calls, unpriced, ...}`. The gateway has no
        // timezone database, so the window is UTC and `tz` is accepted but only
        // echoed: a page that sends its zone gets a UTC day, not a wrong one.
        "usage:day" => ("usage", "day"),
        "providers:list" => ("providers", "list"),
        other => (other, "full"),
    };
    if !granted
        .iter()
        .any(|permission| permission == name || permission == base)
    {
        return Err(ApiError::new(403, "PAGE_READ_NOT_PERMITTED")
            .detail(&format!("the page declares no \"{name}\" permission")));
    }
    let data = match (base, mode) {
        ("providers", "list") => read_provider_list(&state)?,
        ("providers", _) => read_providers(&state)?,
        ("groups", _) => read_groups(&state)?,
        ("requests", _) => read_requests(&state)?,
        ("usage", "summary") => read_usage_summary(&state, input.get("params"))?,
        ("usage", "day") => read_usage_day(&state, input.get("params"))?,
        ("usage", _) => read_usage(&state)?,
        (other, _) => {
            return Err(ApiError::new(400, "PAGE_READ_UNSUPPORTED")
                .detail(&format!("this gateway does not serve \"{other}\"")))
        }
    };
    Ok(Json(json!({ "name": name, "data": data })))
}

/// Connections, without a credential reference or any secret material.
fn read_providers(state: &GatewayContext) -> Result<Value, ApiError> {
    let rows = state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?;
    let rows: Vec<Value> = rows
        .into_iter()
        .take(MAX_ROWS)
        .map(|connection| {
            json!({
                "provider_id": connection.provider_id,
                "display_name": connection.display_name,
                "status": connection.status,
                "enabled": connection.enabled,
                "package_name": connection.package_name,
            })
        })
        .collect();
    Ok(json!({ "connections": rows }))
}

fn read_groups(state: &GatewayContext) -> Result<Value, ApiError> {
    let groups = state.store.route_groups().map_err(ApiError::storage)?;
    let rows: Vec<Value> = groups
        .into_iter()
        .take(MAX_ROWS)
        .map(|group| {
            json!({
                "name": group.name,
                "strategy": group.strategy,
                "members": group.members.len(),
            })
        })
        .collect();
    Ok(json!({ "groups": rows }))
}

fn read_requests(state: &GatewayContext) -> Result<Value, ApiError> {
    let requests = state.store.requests().map_err(ApiError::storage)?;
    let rows: Vec<Value> = requests
        .iter()
        .take(MAX_ROWS)
        .map(|request| {
            json!({
                "created_at": request.created_at,
                "model": request.model,
                "status": request.status,
                "source": request.source_id,
            })
        })
        .collect();
    Ok(json!({ "requests": rows, "total": requests.len() }))
}

/// The reference's `providers:list`: one row per provider, not per connection.
fn read_provider_list(state: &GatewayContext) -> Result<Value, ApiError> {
    let rows = state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?;
    let mut seen = std::collections::HashSet::new();
    let list: Vec<Value> = rows
        .into_iter()
        .filter(|connection| seen.insert(connection.provider_id.clone()))
        .take(MAX_ROWS)
        .map(|connection| json!({ "id": connection.provider_id, "name": connection.display_name }))
        .collect();
    Ok(Value::Array(list))
}

/// The reference's `usage:summary`: calls, errors, tokens and cost for a period,
/// with the busiest models. Aggregated in SQL, like the console's own overview.
fn read_usage_summary(state: &GatewayContext, params: Option<&Value>) -> Result<Value, ApiError> {
    let period = params
        .and_then(|params| params.get("period"))
        .and_then(Value::as_str)
        .unwrap_or("today");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0);
    let since = match period {
        // UTC midnight. The reference runs on one machine and its "today" is that
        // machine's day; a gateway can be reached from anywhere, so the boundary
        // has to be stated rather than guessed.
        "today" => now - now % 86_400_000,
        "7d" => now.saturating_sub(7 * 86_400_000),
        "30d" => now.saturating_sub(30 * 86_400_000),
        _ => {
            return Err(
                ApiError::new(400, "PAGE_READ_PARAMS_INVALID").detail("period is today, 7d or 30d")
            )
        }
    };
    let rows = state
        .store
        .request_insights(since, now)
        .map_err(ApiError::storage)?;
    let calls: u64 = rows.iter().map(|row| row.calls).sum();
    let errors: u64 = rows.iter().map(|row| row.failed).sum();
    let tokens: u64 = rows
        .iter()
        .map(|row| row.input_tokens + row.output_tokens)
        .sum();
    let cost: f64 = rows.iter().map(|row| row.cost_usd).sum();
    let mut top: Vec<&gateway_storage::requests::ModelInsight> = rows.iter().collect();
    top.sort_by(|a, b| b.calls.cmp(&a.calls).then(a.model.cmp(&b.model)));
    let models: Vec<Value> = top
        .into_iter()
        .take(20)
        .map(|row| {
            json!({
                "model": row.model,
                "calls": row.calls,
                "errors": row.failed,
                "tokens": row.input_tokens + row.output_tokens,
                "cost": row.cost_usd,
            })
        })
        .collect();
    Ok(json!({
        "calls": calls,
        "errors": errors,
        "tokens": tokens,
        "cost": (cost * 1_000_000.0).round() / 1_000_000.0,
        "period": period,
        "models": models,
    }))
}

/// The community's `usage:day`: one UTC calendar day, or a window ending on it,
/// in the shape the page plugins read.
///
/// The contract, taken from the pages themselves (`page-day-card`,
/// `page-coding-daily`, `gateway-hindsight`):
/// - `params.date` is `YYYY-MM-DD`, **and an empty date means today** — the page
///   asks `{ date: "", tz }` to learn the gateway's current date and day list.
/// - `params.from` opens a window: a `YYYY-MM-DD`, or the literal `all` for every
///   day with traffic up to `date`. It is echoed back, because the page decides
///   whether it got a span or a single day by looking at it.
/// - the answer carries flat `input` / `output` / `cacheRead` / `cacheWrite` /
///   `cacheUnknown` totals plus a `days` array of the same fields per day, since
///   the cards compute a streak, an average and a cache hit rate from those rows.
///
/// `tz` is accepted and echoed only: the gateway has no timezone database, so
/// days are cut in UTC, and a page that asked for another zone gets a stated UTC
/// day rather than a silently wrong local one.
fn read_usage_day(state: &GatewayContext, params: Option<&Value>) -> Result<Value, ApiError> {
    let params = params.cloned().unwrap_or(Value::Null);
    let today_ms = now_ms();
    let today_days = today_ms / 86_400_000;
    let (y, m, d) = civil_from_days(today_days as i64);
    let today = format!("{y:04}-{m:02}-{d:02}");

    let asked = params
        .get("date")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    // An empty date is the documented way to ask "what is today, and what days
    // have you got" — refusing it made the Day card show a read error.
    let date = if asked.is_empty() {
        today.clone()
    } else {
        asked.to_owned()
    };
    let end = utc_day_start_ms(&date).ok_or_else(|| {
        ApiError::new(400, "PAGE_READ_PARAMS_INVALID").detail("date is not a valid YYYY-MM-DD")
    })?;

    let from_text = params
        .get("from")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| date.clone());
    let start = if from_text == "all" {
        0
    } else {
        let value = utc_day_start_ms(&from_text).ok_or_else(|| {
            ApiError::new(400, "PAGE_READ_PARAMS_INVALID")
                .detail("from is not a valid YYYY-MM-DD or \"all\"")
        })?;
        if value > end {
            return Err(ApiError::new(400, "PAGE_READ_PARAMS_INVALID").detail("from is after date"));
        }
        value
    };
    let until = end.saturating_add(86_400_000);
    let tz = params.get("tz").and_then(Value::as_str).unwrap_or("UTC");

    let rows = state
        .store
        .request_days(start, until)
        .map_err(ApiError::storage)?;
    let sum = |pick: fn(&gateway_storage::requests::RequestDay) -> u64| -> u64 {
        rows.iter().map(pick).sum()
    };
    let calls: u64 = sum(|row| row.calls);
    let errors: u64 = sum(|row| row.failed.saturating_add(row.cancelled));
    let priced: u64 = sum(|row| row.priced_calls);
    let input = sum(|row| row.input_tokens);
    let output = sum(|row| row.output_tokens);
    let cache_read = sum(|row| row.cache_read_tokens);
    let cache_write = sum(|row| row.cache_write_tokens);
    let cache_unknown = sum(|row| row.cache_unknown_tokens);
    let cost: f64 = rows.iter().map(|row| row.cost_usd).sum();
    let round = |value: f64| (value * 1_000_000.0).round() / 1_000_000.0;

    Ok(json!({
        "date": date,
        "from": from_text,
        "today": today,
        "tz": tz,
        "calls": calls,
        "errors": errors,
        "succeeded": sum(|row| row.succeeded),
        "cancelled": sum(|row| row.cancelled),
        "priced": priced,
        // Calls that carried no price: a page subtracting this from `calls` gets
        // the priced count, which is what the reference publishes.
        "unpriced": calls.saturating_sub(priced),
        "input": input,
        "output": output,
        "cacheRead": cache_read,
        "cacheWrite": cache_write,
        "cacheUnknown": cache_unknown,
        "prompt": sum(|row| row.prompt_tokens),
        // Kept for pages written against the earlier single-figure shape.
        "tokens": input + output,
        "cost": round(cost),
        "days": rows.iter().map(|row| json!({
            "date": row.date,
            "calls": row.calls,
            "errors": row.failed + row.cancelled,
            "priced": row.priced_calls,
            "unpriced": row.calls.saturating_sub(row.priced_calls),
            "input": row.input_tokens,
            "output": row.output_tokens,
            "cacheRead": row.cache_read_tokens,
            "cacheWrite": row.cache_write_tokens,
            "cacheUnknown": row.cache_unknown_tokens,
            "prompt": row.prompt_tokens,
            "tokens": row.input_tokens + row.output_tokens,
            "cost": round(row.cost_usd),
        })).collect::<Vec<_>>(),
        // The per-model split, still useful and what the console's own views use.
        "models": state
            .store
            .request_insights(start, until)
            .map_err(ApiError::storage)?
            .iter()
            .take(20)
            .map(|row| json!({
                "model": row.model,
                "calls": row.calls,
                "errors": row.failed,
                "tokens": row.input_tokens + row.output_tokens,
                "cost": round(row.cost_usd),
            }))
            .collect::<Vec<_>>(),
    }))
}

/// Days since 1970-01-01 → `(year, month, day)` in the same arithmetic as
/// `utc_day_start_ms` (Howard Hinnant's civil-from-days). Only used by tests and
/// by nothing else? It also lets a caller turn a stored timestamp back into a
/// `usage:day` date without a calendar crate.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `YYYY-MM-DD` → milliseconds at UTC midnight of that day. `None` for anything
/// that does not name a real date. Days-from-civil (Howard Hinnant): arithmetic
/// only, no clock or timezone lookup, so the result is the same everywhere.
fn utc_day_start_ms(text: &str) -> Option<u64> {
    let mut parts = text.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let lengths = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day > lengths[(month - 1) as usize] {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    if days < 0 {
        return None;
    }
    Some(days as u64 * 86_400_000)
}

fn read_usage(state: &GatewayContext) -> Result<Value, ApiError> {
    let requests = state.store.requests().map_err(ApiError::storage)?;
    let mut by_model: HashMap<&str, u64> = HashMap::new();
    let mut failed = 0u64;
    for request in requests.iter().take(MAX_ROWS * 5) {
        *by_model.entry(request.model.as_str()).or_insert(0) += 1;
        if request.status_code >= 400 {
            failed += 1;
        }
    }
    let mut models: Vec<(&str, u64)> = by_model.into_iter().collect();
    models.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let by_model: Vec<Value> = models
        .into_iter()
        .take(MAX_ROWS)
        .map(|(model, count)| json!({ "model": model, "calls": count }))
        .collect();
    Ok(json!({ "calls": requests.len(), "failed": failed, "by_model": by_model }))
}

/// The bridge the page loads: `_magpie/bridge.js`.
///
/// It is served from a fixed string, not from the package, so a page cannot
/// replace the code that polices it. Every call is a `postMessage` to the
/// console; the console answers with the same id.
pub const BRIDGE_JS: &str = r#"// gateway·next page bridge. Relays to the console over postMessage.
(() => {
  const pending = new Map();
  let next = 1;
  const call = (kind, payload) => new Promise((resolve, reject) => {
    const id = next++;
    pending.set(id, { resolve, reject });
    parent.postMessage({ magpieBridge: true, id, kind, payload }, "*");
  });
  window.addEventListener("message", (event) => {
    const message = event.data;
    if (!message || message.magpieBridgeReply !== true) return;
    const waiter = pending.get(message.id);
    if (!waiter) return;
    pending.delete(message.id);
    if (message.ok) waiter.resolve(message.data);
    else waiter.reject(new Error(message.error || "bridge call failed"));
  });
  const theme = { current: "light", listeners: new Set() };
  const themeValue = () => ({ dark: theme.current === "dark", lang: document.documentElement.lang, tokens: {} });
  const subscribe = (listener) => { theme.listeners.add(listener); listener(themeValue()); };
  // `await magpie.ready` (the reference's promise) and `magpie.ready()` (this
  // gateway's older function) both work: the function is a thenable.
  let readyOnce = null;
  const ready = () => (readyOnce || (readyOnce = call("ready", {}).catch(() => null)));
  ready.then = (ok, fail) => ready().then(ok, fail);
  ready.catch = (fail) => ready().catch(fail);
  ready.finally = (done) => ready().finally(done);
  let lastOptionsSet = 0;
  let lastOpenPlugin = 0;
  // A menu item picked before the page gave its handler waits for it, as the
  // reference does: the click is not lost because the page was still loading.
  const queuedActions = [];
  let actionHandler = null;
  const runAction = (payload) => {
    if (actionHandler) {
      try { actionHandler(payload); } catch (error) { console.error(error); }
    } else {
      queuedActions.push(payload);
    }
  };
  // A panel is as tall as it draws (up to 2400px, enforced by the console). The
  // page reports its height; the console listens only for panels, so a page in a
  // drawer reporting one costs nothing.
  let lastHeight = 0;
  const reportHeight = () => {
    const body = document.body ? document.body.scrollHeight : 0;
    const height = Math.max(document.documentElement.scrollHeight, body);
    if (Math.abs(height - lastHeight) < 2) return;
    lastHeight = height;
    parent.postMessage({ magpiePanelHeight: true, height }, "*");
  };
  window.magpie = {
    ready,
    read: (name, params) => call("read", { name, params: params ?? null }),
    options: {
      get: () => call("options.get", {}),
      set: (value) => {
        const now = Date.now();
        if (now - lastOptionsSet < 1000) return Promise.reject(new Error("options can be saved once a second"));
        lastOptionsSet = now;
        return call("options.set", { value });
      },
    },
    // Opens the install sheet for an npm package over the page; it installs
    // nothing until the reader presses Install. Once each 1.5 seconds.
    openPlugin: (name) => {
      const now = Date.now();
      if (now - lastOpenPlugin < 1500) return Promise.reject(new Error("openPlugin can be called once each 1.5 seconds"));
      lastOpenPlugin = now;
      return call("openPlugin", { name: String(name || "") });
    },
    // Items in the console's provider and agent menus call this.
    onAction: (handler) => {
      actionHandler = typeof handler === "function" ? handler : null;
      if (actionHandler) {
        while (queuedActions.length) runAction(queuedActions.shift());
      }
    },
    theme: {
      get current() { return theme.current; },
      get dark() { return theme.current === "dark"; },
      get lang() { return document.documentElement.lang; },
      get tokens() { return {}; },
      onTheme: subscribe,
    },
    onTheme: subscribe,
  };
  window.addEventListener("message", (event) => {
    const message = event.data;
    if (message && message.magpieAction === true) {
      runAction({ id: message.id, provider: message.provider, agent: message.agent });
    }
  });
  if (window.ResizeObserver) new ResizeObserver(reportHeight).observe(document.documentElement);
  window.addEventListener("load", reportHeight);
  setTimeout(reportHeight, 0);
  setTimeout(reportHeight, 300);
  window.addEventListener("message", (event) => {
    const message = event.data;
    if (!message || message.magpieTheme !== true) return;
    theme.current = message.theme === "dark" ? "dark" : "light";
    document.documentElement.dataset.theme = theme.current;
    for (const listener of theme.listeners) listener(themeValue());
  });
})();
"#;

/// `GET /pkg-page/{id}/{token}/_magpie/bridge.js`
pub async fn bridge(Path((id, token)): Path<(String, String)>) -> Result<Response, ApiError> {
    let package_id =
        session_package(&token).ok_or_else(|| ApiError::new(401, "PAGE_SESSION_EXPIRED"))?;
    if package_id != id {
        return Err(ApiError::new(403, "PAGE_SESSION_MISMATCH"));
    }
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        BRIDGE_JS,
    )
        .into_response())
}

/// Whether a request carries a page token that matches, for the audit trail.
#[allow(dead_code)]
fn _token_header_present(headers: &HeaderMap) -> bool {
    headers.contains_key("x-page-token")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_declaration_is_read_from_the_package() {
        let manifest = json!({
            "magpie": {
                "page": { "title": "Usage board", "file": "page/index.html", "icon": "page/icon.svg" },
                "permissions": ["usage", "providers"]
            }
        });
        let page = page_declaration(&manifest).unwrap();
        assert_eq!(page["file"], "page/index.html");
        assert_eq!(page["permissions"], json!(["usage", "providers"]));
    }

    #[test]
    fn a_package_without_a_page_is_refused() {
        assert!(page_declaration(&json!({ "magpie": { "middleware": "./m.js" } })).is_none());
        assert!(page_declaration(&json!({ "magpie": { "page": { "title": "x" } } })).is_none());
    }

    #[test]
    fn a_page_service_declaration_is_read() {
        let page =
            json!({ "file": "page/index.html", "service": { "port": 8790, "option": "port" } });
        assert_eq!(service_spec(&page), Some((8790, "port".to_owned())));
        // The option name defaults to `port`; an invalid port means "no service".
        let defaulted = json!({ "file": "x.html", "service": { "port": 3491 } });
        assert_eq!(service_spec(&defaulted), Some((3491, "port".to_owned())));
        assert_eq!(service_spec(&json!({ "file": "x.html" })), None);
        assert_eq!(service_spec(&json!({ "service": { "port": 0 } })), None);
        assert_eq!(service_spec(&json!({ "service": { "port": 70000 } })), None);
    }

    #[test]
    fn the_service_module_is_the_one_the_package_names() {
        let manifest = json!({
            "exports": { ".": "./opencode2.mjs" },
            "main": "./opencode.mjs"
        });
        assert_eq!(module_entry(&manifest).as_deref(), Some("opencode2.mjs"));
        let hook_only = json!({ "magpie": { "middleware": "./src/index.js" } });
        assert_eq!(module_entry(&hook_only).as_deref(), Some("src/index.js"));
        assert_eq!(module_entry(&json!({})), None);
    }

    #[test]
    fn panels_and_actions_are_validated_and_capped() {
        let manifest = json!({
            "magpie": {
                "panels": [
                    { "slot": "usage", "file": "./ui/a.html" },
                    { "slot": "agents", "file": "ui/b.html" },
                    { "slot": "elsewhere", "file": "ui/c.html" },
                    { "slot": "provider", "file": "../x.html" }
                ],
                "actions": [
                    { "id": "check", "menu": "provider", "titles": { "zh": "查余额", "toolonglanguage": "x" } },
                    { "id": "Bad Id", "menu": "provider" },
                    { "id": "x", "menu": "elsewhere" },
                    { "id": "check", "menu": "agent" }
                ]
            }
        });
        let panels = panels_declaration(&manifest);
        // The unknown slot and the escaping file are dropped; `./` is normalised.
        assert_eq!(panels.len(), 2);
        assert_eq!(panels[0]["file"], "ui/a.html");
        assert_eq!(panels[1]["slot"], "agents");
        let actions = actions_declaration(&manifest);
        // The malformed id, the unknown menu and the duplicate id are dropped.
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0]["id"], "check");
        assert_eq!(actions[0]["titles"]["zh"], "查余额");
        assert!(actions[0]["titles"].get("toolonglanguage").is_none());

        let many: Vec<Value> = (0..12)
            .map(|index| json!({ "slot": "usage", "file": format!("p/{index}.html") }))
            .collect();
        let capped = panels_declaration(&json!({ "magpie": { "panels": many } }));
        assert_eq!(capped.len(), MAX_PANELS);
    }

    #[test]
    fn a_page_may_name_a_replaceable_built_in() {
        let page = page_declaration(&json!({
            "magpie": { "page": { "file": "p.html", "replaces": "usage" } }
        }))
        .unwrap();
        assert_eq!(page["replaces"], "usage");
        let unknown = page_declaration(&json!({
            "magpie": { "page": { "file": "p.html", "replaces": "overview" } }
        }))
        .unwrap();
        // A page cannot claim a place this console does not hand over.
        assert_eq!(unknown["replaces"], "");
    }

    #[test]
    fn tokens_differ() {
        let first = random_token();
        let second = random_token();
        assert_eq!(first.len(), 32);
        assert_ne!(first, second);
    }
}
