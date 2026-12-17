//! A warm, long-lived host for one gateway module.
//!
//! A strategy decision used to start a process, load the module and throw the
//! process away — hundreds of milliseconds for a function that is supposed to
//! cost a few. This keeps one Node child per enabled gateway package, loads the
//! module once, and answers over a line protocol:
//!
//! ```text
//! gateway -> child   {"id":7,"op":"run","strategy":"ceiling","pool":…,"seats":[…]}
//! child -> gateway   {"id":7,"ok":true,"order":[1,0]}
//! ```
//!
//! Two rules keep a plugin from hurting the gateway:
//!
//!   * **one process per package**, so a plugin's own `setInterval` (a load
//!     report, for example) works and its module is imported once;
//!   * a call that misses its budget kills the host, and the next caller starts a
//!     fresh one. A hung plugin therefore costs one call, not every call after it.
//!
//! The child is spawned through `gateway-provider-host gateway-serve`, so the
//! permission model (reads limited to the package, no writes, no network) stays
//! in the one place that already implements it.
use serde_json::Value;
use std::{
    collections::HashMap,
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex, PoisonError,
    },
    time::Duration,
};

/// How long one call may take once the host is warm.
///
/// Magpie gives a strategy 20 ms in-process. This crosses a process boundary and
/// can be scheduled behind other work on a loaded machine — measured around
/// 10 ms idle, but a 500 ms cap produced false failures under load, and a false
/// fallback is worse than a slower decision. A plugin that really hangs still
/// costs at most this.
pub const CALL_BUDGET: Duration = Duration::from_secs(2);

/// Replies waiting for their id: the reader thread resolves them, the caller
/// waits with a budget.
type Pending = Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>>;

pub struct GatewayRpc {
    write: mpsc::SyncSender<String>,
    pending: Pending,
    alive: Arc<AtomicBool>,
    next: AtomicU64,
    child: Arc<Mutex<Option<Child>>>,
}

impl GatewayRpc {
    pub fn spawn(dir: &Path) -> Result<Arc<Self>, String> {
        Self::spawn_mode(dir, "gateway-serve")
    }

    /// Start the relay in a named mode (`gateway-serve`, `hooks-serve`). The
    /// protocol is the same; only the script the host loads differs.
    pub fn spawn_mode(dir: &Path, mode: &str) -> Result<Arc<Self>, String> {
        let host = crate::provider_host::host_executable()?;
        let mut child = Command::new(host)
            .arg(mode)
            .arg(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "gateway host could not start".to_owned())?;
        let mut stdin: ChildStdin = child
            .stdin
            .take()
            .ok_or_else(|| "gateway host stdin unavailable".to_owned())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "gateway host stdout unavailable".to_owned())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "gateway host stderr unavailable".to_owned())?;

        let (write, write_rx) = mpsc::sync_channel::<String>(64);
        std::thread::spawn(move || {
            use std::io::Write;
            for line in write_rx {
                if writeln!(stdin, "{line}").is_err() {
                    break;
                }
                let _ = stdin.flush();
            }
            // Dropping stdin ends the child's serve loop.
        });

        let pending: Pending = Arc::default();
        let alive = Arc::new(AtomicBool::new(true));
        let reader_pending = pending.clone();
        let reader_alive = alive.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
            {
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let Some(id) = value.get("id").and_then(Value::as_u64) else {
                    continue;
                };
                if let Some(sender) = reader_pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id)
                {
                    let _ = sender.send(Ok(value));
                }
            }
            // The child ended: fail everything still waiting instead of letting
            // each caller sit out its own timeout.
            reader_alive.store(false, Ordering::SeqCst);
            let waiting: Vec<_> = reader_pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .drain()
                .map(|(_, sender)| sender)
                .collect();
            for sender in waiting {
                let _ = sender.send(Err("the gateway host exited".to_owned()));
            }
        });
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stderr)
                .lines()
                .map_while(Result::ok)
            {
                // A plugin's own logging; kept on the operator's console only
                // in debug builds, as the other hosts do.
                #[cfg(debug_assertions)]
                eprintln!("[gateway-host] {line}");
                #[cfg(not(debug_assertions))]
                let _ = line;
            }
        });

        let child = Arc::new(Mutex::new(Some(child)));
        Ok(Arc::new(Self {
            write,
            pending,
            alive,
            next: AtomicU64::new(1),
            child,
        }))
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// One request, one answer. On a timeout the host is killed: a plugin that
    /// hangs once must not be able to hang the next call too.
    pub fn call(&self, mut request: Value, budget: Duration) -> Result<Value, String> {
        if !self.alive() {
            return Err("the gateway host is not running".to_owned());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        request["id"] = Value::from(id);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, tx);
        if self.write.try_send(request.to_string()).is_err() {
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            return Err("the gateway host is busy".to_owned());
        }
        match rx.recv_timeout(budget) {
            Ok(Ok(value)) => {
                if value.get("ok").and_then(Value::as_bool) == Some(true) {
                    Ok(value)
                } else {
                    Err(value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("the gateway host failed")
                        .chars()
                        .take(300)
                        .collect())
                }
            }
            Ok(Err(why)) => Err(why),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
                self.kill();
                Err("the gateway host missed its budget".to_owned())
            }
        }
    }

    /// Fire and forget: used for `onUsage`, which must never make a request wait.
    /// A full queue drops the row, which is the reference's own rule.
    pub fn notify(&self, mut request: Value) -> bool {
        if !self.alive() {
            return false;
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        request["id"] = Value::from(id);
        self.write.try_send(request.to_string()).is_ok()
    }

    pub fn kill(&self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Some(mut child) = self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for GatewayRpc {
    fn drop(&mut self) {
        self.kill();
    }
}

/// One enabled package's host: the process plus what it declared when it started.
pub struct PackageHost {
    pub rpc: Arc<GatewayRpc>,
    pub strategies: Vec<String>,
    pub usage: bool,
}

/// Start a host and ask what it declares. `None` when the package cannot be
/// hosted at all (no module, no materialised directory, no runtime).
pub fn start(dir: &Path) -> Option<PackageHost> {
    let rpc = GatewayRpc::spawn(dir).ok()?;
    let info = rpc
        .call(serde_json::json!({ "op": "list" }), Duration::from_secs(5))
        .ok()?;
    let strategies = info
        .get("strategies")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let usage = info.get("usage").and_then(Value::as_bool).unwrap_or(false);
    Some(PackageHost {
        rpc,
        strategies,
        usage,
    })
}
