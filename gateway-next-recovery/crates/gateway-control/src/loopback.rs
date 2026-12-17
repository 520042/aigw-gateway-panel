//! A short-lived HTTP listener on `127.0.0.1`, for platforms that demand it.
//!
//! Several platforms validate the OAuth callback **before showing any login UI**: the
//! authorize page refuses to render unless `redirect_uri` matches
//! `^http://127.0.0.1:<port>/<path>$` exactly. Trae is the clearest case — verified
//! live, `http://localhost:18080/authorize` is answered with "登录失败 网络错误"
//! while the identical URL with `127.0.0.1` works.
//!
//! A gateway that only offers its own public origin therefore cannot complete those
//! logins at all, which is why this listener exists: it binds a loopback port, hands
//! the platform that address, receives the redirect there, and closes.
//!
//! ## When this is possible, and when it is a lie
//!
//! It works when the operator's browser and the gateway are **the same machine** —
//! the self-hosted case. It cannot work when the gateway runs on a server: the
//! operator's browser would be redirecting to *its own* loopback, not the server's.
//!
//! So the listener is opt-in and the console has to say so. A login that silently
//! cannot finish is worse than one that says "this needs the gateway on your own
//! machine".
//!
//! ## Lifetime
//!
//! One listener per started login, closed when the flow ends. The port is chosen by
//! the OS (`:0`) because a fixed port collides with whatever else the operator runs;
//! the platform only requires that the callback path and host match what was declared.
//!
//! ## Why the result is shared rather than consumed
//!
//! The console polls a login every couple of seconds, and the poll is also what
//! performs the code exchange. So the listener cannot hand its result to *one*
//! caller: a poll that runs before the browser arrives must leave the listener
//! waiting, and every later poll must see the same captured callback. `Loopback` is
//! therefore a cheap handle onto a shared slot, cloned out of the flow on each poll.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, Notify};

/// How long a loopback listener stays open waiting for the browser.
///
/// Shorter than the login flow's own TTL on purpose: past this the operator has to
/// start again, and a listener that outlives the flow would accept a callback nobody
/// is waiting for.
const LISTENER_TTL: Duration = Duration::from_secs(600);

type Query = HashMap<String, String>;

/// What the browser sent back, once it has.
#[derive(Default)]
struct Captured {
    /// A plain `std` mutex: the critical section is one assignment, and every reader
    /// takes it for a clone. Never held across an await.
    result: StdMutex<Option<Query>>,
    /// Why the code exchange failed, so the next poll reports the same reason instead
    /// of presenting a spent code to the platform again.
    failure: StdMutex<Option<String>>,
    arrived: Notify,
}

/// One bound listener waiting for one redirect.
///
/// Cheap to clone: the socket and the captured query live behind the `Arc`.
#[derive(Clone)]
pub struct Loopback {
    /// The address the platform must be told about, e.g. `http://127.0.0.1:51234/authorize`.
    pub redirect_uri: String,
    captured: Arc<Captured>,
    /// Dropping *the last* handle aborts the accept loop.
    alive: Arc<Alive>,
}

/// Closes the listener when the flow that owns it is gone.
///
/// A separate `Arc` rather than a field on the listener itself, because every clone
/// keeps the socket open: the port must survive until the last poll of the flow has
/// finished, and no longer.
struct Alive {
    closed: AtomicBool,
    shutdown: StdMutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

impl Drop for Alive {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        let sender = match self.shutdown.lock() {
            Ok(mut shutdown) => shutdown.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(sender) = sender {
            let _ = sender.send(());
        }
    }
}

impl Loopback {
    /// Wait up to `budget` for the browser, returning the query parameters as sent.
    ///
    /// Nothing is interpreted here: whether a `code`, a `refreshToken` or an `error`
    /// arrived is the caller's decision. `None` means "not yet", which is not an
    /// error — the console simply polls again.
    pub async fn wait_for(&self, budget: Duration) -> Option<Query> {
        if let Some(captured) = self.captured() {
            return Some(captured);
        }
        // The value is stored before `notify_waiters`, so a waiter that arrives just
        // before the redirect still sees it: the re-read below picks it up.
        let _ = tokio::time::timeout(budget, self.captured.arrived.notified()).await;
        self.captured()
    }

    /// The callback, if the browser has already been here.
    pub fn captured(&self) -> Option<Query> {
        match self.captured.result.lock() {
            Ok(result) => result.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Deliver a callback the browser handed over out of band.
    ///
    /// The operator's browser may be on a different machine from the gateway — a
    /// server deployment, a phone, a Docker container. In that case the redirect goes
    /// to *their* loopback and never reaches this listener, but the address bar still
    /// holds the whole callback. Pasting that URL back is how the reference
    /// implementations solve it (Agent2API's `POST /api/session/login/callback`,
    /// trae2api-cn's generated local helper, CPA-Manager's "paste the whole callback
    /// URL, do not pick out code/state yourself").
    ///
    /// The delivered query goes into the *same* slot the socket writes, so the rest of
    /// the flow — state check, one-shot exchange, account write — is one code path.
    /// A wrong or absent state is therefore rejected exactly as it would be for a real
    /// redirect; this is a delivery channel, not a bypass.
    ///
    /// Returns whether the value was accepted. `false` means a callback had already
    /// been delivered: the first one wins, so a second paste cannot replace a code the
    /// platform has already been asked to honour.
    pub fn deliver(&self, query: Query) -> bool {
        if self.captured().is_some() {
            return false;
        }
        match self.captured.result.lock() {
            Ok(mut result) => {
                if result.is_some() {
                    return false;
                }
                *result = Some(query);
            }
            Err(poisoned) => {
                let mut result = poisoned.into_inner();
                if result.is_some() {
                    return false;
                }
                *result = Some(query);
            }
        }
        self.captured.arrived.notify_waiters();
        true
    }

    /// Record that this callback could not be turned into a credential.
    ///
    /// Without this the next poll would re-exchange an authorization code the platform
    /// has already spent, and report a *second* platform error as if it were new.
    pub fn fail(&self, reason: String) {
        match self.captured.failure.lock() {
            Ok(mut failure) => *failure = Some(reason),
            Err(poisoned) => *poisoned.into_inner() = Some(reason),
        }
    }

    /// The recorded failure, if the exchange has already been attempted.
    pub fn failure(&self) -> Option<String> {
        match self.captured.failure.lock() {
            Ok(failure) => failure.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Whether the listener was closed before a callback arrived.
    pub fn is_closed(&self) -> bool {
        self.alive.closed.load(Ordering::SeqCst)
    }
}

/// Bind a loopback listener for `path` and return the URL to declare.
///
/// `path` is validated as a simple leading-slash path: a value containing a scheme,
/// a query or a fragment would let a manifest point the callback somewhere else.
pub async fn listen(path: &str) -> Result<Loopback, LoopbackError> {
    listen_on("127.0.0.1", path).await
}

/// Bind a listener and declare `host` in the redirect, binding on loopback regardless.
///
/// `host` only changes what the *platform* is told, never where the socket listens: a
/// manifest that names `localhost` — Antigravity's Google desktop client does — must
/// still be reached through this machine's loopback, and `localhost` resolves there.
pub async fn listen_on(host: &str, path: &str) -> Result<Loopback, LoopbackError> {
    let path = normalise_path(path)?;
    let host = normalise_host(host)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|_| LoopbackError::Bind)?;
    let port = listener
        .local_addr()
        .map_err(|_| LoopbackError::Bind)?
        .port();
    let redirect_uri = format!("http://{host}:{port}{path}");

    let captured = Arc::new(Captured::default());
    let (shutdown, mut stop) = tokio::sync::oneshot::channel::<()>();
    let alive = Arc::new(Alive {
        closed: AtomicBool::new(false),
        shutdown: StdMutex::new(Some(shutdown)),
    });
    let wanted = path;

    let sink = Arc::clone(&captured);
    tokio::spawn(async move {
        // Bounds the whole listener, not just one connection: an accepted socket that
        // never sends a request must not keep the port bound past the flow.
        let lifetime = tokio::time::sleep(LISTENER_TTL);
        tokio::pin!(lifetime);
        loop {
            let accepted = tokio::select! {
                _ = &mut stop => return,
                _ = &mut lifetime => return,
                accepted = listener.accept() => accepted,
            };
            let Ok((mut socket, _)) = accepted else {
                return;
            };
            let Some(query) = read_request(&mut socket, &wanted).await else {
                // Not the callback path: answer 404 and keep waiting. Browsers request
                // `/favicon.ico` unprompted, and treating that as the callback would
                // end the flow with an empty result.
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            };
            // Answered before the value is published: the operator's browser should see
            // the closing page even if the poll task has already gone away.
            let body = "You can close this window and return to the console.";
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.flush().await;
            match sink.result.lock() {
                Ok(mut result) => *result = Some(query),
                Err(poisoned) => *poisoned.into_inner() = Some(query),
            }
            sink.arrived.notify_waiters();
            return;
        }
    });

    Ok(Loopback {
        redirect_uri,
        captured,
        alive,
    })
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum LoopbackError {
    /// The path a manifest asked for is not a plain path.
    InvalidPath,
    /// The host a manifest asked for is not usable in a loopback redirect.
    InvalidHost,
    /// The port could not be bound (no loopback interface, or the sandbox forbids it).
    Bind,
}

/// Only the two spellings a platform actually validates. Anything else would point the
/// browser at a host this process is not listening on, so it is refused rather than
/// declared and left to fail in the browser.
fn normalise_host(host: &str) -> Result<String, LoopbackError> {
    match host.trim() {
        "127.0.0.1" => Ok("127.0.0.1".to_owned()),
        "localhost" => Ok("localhost".to_owned()),
        _ => Err(LoopbackError::InvalidHost),
    }
}

fn normalise_path(path: &str) -> Result<String, LoopbackError> {
    let trimmed = path.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || !trimmed.starts_with('/')
        || trimmed.contains("://")
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        || trimmed.split('/').any(|segment| segment == "..")
    {
        return Err(LoopbackError::InvalidPath);
    }
    Ok(trimmed.to_owned())
}

/// Read one HTTP request and return its query parameters when the path matches.
///
/// Only the request line is read: a callback carries everything in the query string,
/// and reading a body would let an arbitrary client stream bytes at the listener.
async fn read_request(
    socket: &mut tokio::net::TcpStream,
    wanted: &str,
) -> Option<HashMap<String, String>> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        // 8 KiB is far more than a callback needs and bounds what a stray client can
        // make this allocate.
        if buffer.len() > 8 * 1024 {
            return None;
        }
        let read = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut chunk))
            .await
            .ok()?
            .ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buffer);
    let mut lines = text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?;
    if method != "GET" {
        return None;
    }
    let target = parts.next()?;
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    };
    if path != wanted {
        return None;
    }
    Some(parse_query(query.unwrap_or("")))
}

/// Percent-decode `key=value&…` into a map, keeping the first value of a repeated key.
fn parse_query(query: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode(key);
        if out.contains_key(&key) {
            continue;
        }
        out.insert(key, decode(value));
    }
    out
}

fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    None => {
                        out.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One registry of listeners, so a cancelled login can close its port immediately.
///
/// Entries age out on insert rather than on read: a login that is never polled again
/// — the operator closed the console — would otherwise leave its listener registered
/// forever. The listener's own lifetime closes the socket; this only keeps the map
/// from growing.
#[derive(Default)]
pub struct Listeners(Mutex<HashMap<String, (Instant, Loopback)>>);

impl Listeners {
    pub async fn insert(&self, id: String, loopback: Loopback) {
        let mut listeners = self.0.lock().await;
        listeners.retain(|_, (created, _)| created.elapsed() < LISTENER_TTL);
        listeners.insert(id, (Instant::now(), loopback));
    }

    /// A handle onto an existing listener, for a poll that may need to read it.
    pub async fn get(&self, id: &str) -> Option<Loopback> {
        let listeners = self.0.lock().await;
        listeners.get(id).map(|(_, loopback)| loopback.clone())
    }

    /// Remove a listener, closing its port.
    ///
    /// Used when the flow ends: leaving the socket bound would let a redirect arrive
    /// for a login nobody is watching.
    pub async fn remove(&self, id: &str) {
        self.0.lock().await.remove(id);
    }
}

/// Share the registry without exposing the map.
pub type SharedListeners = Arc<Listeners>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_path_cannot_point_somewhere_else() {
        for bad in [
            "",
            "authorize",
            "http://evil.example/authorize",
            "/a?b",
            "/a#b",
            "/../x",
        ] {
            assert_eq!(
                normalise_path(bad),
                Err(LoopbackError::InvalidPath),
                "{bad:?} must be refused"
            );
        }
        assert_eq!(normalise_path("/authorize").unwrap(), "/authorize");
        assert_eq!(normalise_path("/auth/callback").unwrap(), "/auth/callback");
    }

    #[test]
    fn query_values_are_decoded_not_taken_verbatim() {
        let parsed = parse_query("code=abc%2Fdef&state=x+y&empty=");
        assert_eq!(parsed.get("code").map(String::as_str), Some("abc/def"));
        assert_eq!(parsed.get("state").map(String::as_str), Some("x y"));
        assert_eq!(parsed.get("empty").map(String::as_str), Some(""));
        // A malformed escape is kept as written rather than dropped.
        assert_eq!(
            parse_query("bad=%zz").get("bad").map(String::as_str),
            Some("%zz")
        );
        // The first value wins, so a repeated key cannot override the code.
        let repeated = parse_query("code=first&code=second");
        assert_eq!(repeated.get("code").map(String::as_str), Some("first"));
    }

    /// Send one request to `host` and read whatever comes back.
    async fn send(host: &str, request: &str) -> String {
        let mut socket = tokio::net::TcpStream::connect(host).await.unwrap();
        socket.write_all(request.as_bytes()).await.unwrap();
        let mut reply = Vec::new();
        let _ = socket.read_to_end(&mut reply).await;
        String::from_utf8_lossy(&reply).into_owned()
    }

    fn host_of(loopback: &Loopback) -> String {
        loopback
            .redirect_uri
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn a_callback_on_the_declared_path_is_captured() {
        let loopback = listen("/authorize").await.unwrap();
        let host = host_of(&loopback);
        // Before the browser arrives, a poll must say "not yet" — not consume anything.
        assert!(loopback.wait_for(Duration::from_millis(10)).await.is_none());

        let reply = send(
            &host,
            "GET /authorize?code=abc&state=s1 HTTP/1.1\r\nHost: x\r\n\r\n",
        )
        .await;
        assert!(reply.contains("200 OK"), "the browser is told it can close");

        let query = loopback
            .wait_for(Duration::from_secs(1))
            .await
            .expect("the callback must be captured");
        assert_eq!(query.get("code").map(String::as_str), Some("abc"));
        assert_eq!(query.get("state").map(String::as_str), Some("s1"));
    }

    #[tokio::test]
    async fn a_stray_request_does_not_end_the_flow() {
        let loopback = listen("/authorize").await.unwrap();
        let host = host_of(&loopback);

        // Browsers ask for this unprompted; it must not be mistaken for the callback.
        send(&host, "GET /favicon.ico HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(loopback.wait_for(Duration::from_millis(10)).await.is_none());

        // Then the real callback still works.
        send(
            &host,
            "GET /authorize?code=real HTTP/1.1\r\nHost: x\r\n\r\n",
        )
        .await;
        let query = loopback.wait_for(Duration::from_secs(1)).await.unwrap();
        assert_eq!(query.get("code").map(String::as_str), Some("real"));
    }

    #[tokio::test]
    async fn a_callback_is_read_by_every_poll_not_just_the_first() {
        let loopback = listen("/authorize").await.unwrap();
        let host = host_of(&loopback);
        send(
            &host,
            "GET /authorize?code=once HTTP/1.1\r\nHost: x\r\n\r\n",
        )
        .await;

        // Two polls racing on one flow: whichever loses the exchange still has to see
        // the callback, or the console would report "not yet" after the browser was
        // already told it was done.
        for _ in 0..2 {
            let query = loopback.wait_for(Duration::from_secs(1)).await.unwrap();
            assert_eq!(query.get("code").map(String::as_str), Some("once"));
        }
    }

    #[tokio::test]
    async fn dropping_the_flow_releases_the_port() {
        let loopback = listen("/authorize").await.unwrap();
        let address = host_of(&loopback);
        let port: u16 = address.rsplit(':').next().unwrap().parse().unwrap();
        drop(loopback);
        // Give the accept loop a moment to observe the shutdown signal.
        tokio::time::sleep(Duration::from_millis(50)).await;
        // Rebinding the same port proves the first listener let go of it.
        let rebind = tokio::net::TcpListener::bind(("127.0.0.1", port)).await;
        assert!(rebind.is_ok(), "the port must be released with the flow");
    }
}
