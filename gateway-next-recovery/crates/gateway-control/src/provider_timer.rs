//! A provider package's factory, kept alive for the timers it starts.
//!
//! Magpie runs a provider plugin in one long-lived host, so a factory's
//! `setInterval` — asking the vendor how busy its models are and reporting
//! through `input.magpie.load` — keeps running between requests. This gateway
//! runs each chat request in its own isolated child, which is deliberate, and a
//! timer cannot live there. So the factory also gets this sidecar: one process
//! per enabled provider package whose only job is to run the factory and let its
//! timers report.
//!
//! What that does *not* give, stated rather than implied: state a factory sets up
//! for its fetch is not shared with the fetch's own process, and the factory runs
//! twice (here and per request). A load report, a usage report and a heartbeat all
//! work; a factory-level cache of its own does not survive into the request.
//!
//! Lifecycle: started when a package is enabled or at boot for enabled packages,
//! stopped when it is disabled, removed, rolled back or replaced by another
//! version. A gateway process exiting closes the pipe, and the child's watchdog
//! ends it too.
use crate::GatewayContext;
use std::{
    collections::HashMap,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
};

pub struct TimerHost {
    child: Mutex<Option<Child>>,
    alive: AtomicBool,
}

impl TimerHost {
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Ask the sidecar to exit, then make sure it did.
    pub fn stop(&self) {
        self.alive.store(false, Ordering::SeqCst);
        let child = self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut child) = child {
            // `shutdown` lets the plugin's own timers stop cleanly; the kill is
            // the guarantee.
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                // A literal, not a format string: the JSON braces would need
                // escaping and the line has no substitutions.
                let _ = stdin.write_all(b"{\"id\":0,\"op\":\"shutdown\"}\n");
                let _ = stdin.flush();
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn registry() -> &'static Mutex<HashMap<PathBuf, Arc<TimerHost>>> {
    static HOSTS: std::sync::OnceLock<Mutex<HashMap<PathBuf, Arc<TimerHost>>>> =
        std::sync::OnceLock::new();
    HOSTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn host_dir(state: &GatewayContext, package_id: &str) -> Option<PathBuf> {
    let root = state.data_dir.as_deref()?;
    let dir = crate::materialize::package_dir(root, package_id);
    dir.join("package.json").is_file().then_some(dir)
}

/// Start (or reuse) the sidecar for one enabled package.
///
/// Returns `None` when the package is not materialised or the host binary or Node
/// is unavailable — the gateway then simply has no vendor load reports, which is
/// the same state as a plugin that reports none.
pub fn ensure(state: &GatewayContext, package_id: &str) -> Option<Arc<TimerHost>> {
    // Only a provider package has a factory whose timers are worth hosting; a
    // tools or page package has no chat side to report for.
    let record = state.store.installed_package(package_id).ok().flatten()?;
    let manifest: serde_json::Value = serde_json::from_str(&record.manifest).unwrap_or_default();
    if manifest.get("kind").and_then(serde_json::Value::as_str) != Some("provider") {
        return None;
    }
    let dir = host_dir(state, package_id)?;
    let mut hosts = registry().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(host) = hosts.get(&dir) {
        if host.alive() {
            return Some(host.clone());
        }
        host.stop();
        hosts.remove(&dir);
    }
    let host_binary = crate::provider_host::host_executable().ok()?;
    let mut child = Command::new(host_binary)
        .arg("provider-timer")
        .arg(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    // The host relays the child's stderr; a `GW-LOAD` line is a report, anything
    // else is the plugin's own logging.
    let stderr = child.stderr.take();
    let stdout = child.stdout.take();
    if let Some(stdout) = stdout {
        // The relay's answers (ready, ping) are not needed: the sidecar has no
        // caller. Draining keeps the pipe from filling.
        std::thread::spawn(move || {
            use std::io::BufRead;
            for _ in std::io::BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
            {}
        });
    }
    if let Some(stderr) = stderr {
        let metrics = state.metrics.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stderr)
                .lines()
                .map_while(Result::ok)
            {
                if let Some(payload) = line.strip_prefix("GW-LOAD ") {
                    if let Ok(report) = serde_json::from_str::<serde_json::Value>(payload) {
                        metrics.apply_report(&report);
                    }
                }
            }
        });
    }
    let host = Arc::new(TimerHost {
        child: Mutex::new(Some(child)),
        alive: AtomicBool::new(true),
    });
    hosts.insert(dir, host.clone());
    Some(host)
}

/// Stop the sidecar for one package (disable, remove, rollback, replace).
pub fn stop(state: &GatewayContext, package_id: &str) {
    let Some(root) = state.data_dir.as_deref() else {
        return;
    };
    let dir = crate::materialize::package_dir(root, package_id);
    let mut hosts = registry().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(host) = hosts.remove(&dir) {
        host.stop();
    }
}

/// Stop every sidecar of a package name except one version (an update, or a
/// rollback). The id is what the registry keys on; the name is what the operator
/// sees as the same package.
pub fn stop_other_versions(state: &GatewayContext, package_name: &str, keep_id: &str) {
    let Ok(all) = state.store.installed_packages() else {
        return;
    };
    for package in all {
        if package.package == package_name && package.id != keep_id {
            stop(state, &package.id);
        }
    }
}

/// Start the sidecars for every enabled provider package. Called once at boot so
/// a restart does not leave a package's timers stopped until its next request.
pub fn start_enabled(state: &GatewayContext) {
    let Ok(all) = state.store.installed_packages() else {
        return;
    };
    for package in all {
        if !package.active {
            continue;
        }
        let _ = ensure(state, &package.id);
    }
}
