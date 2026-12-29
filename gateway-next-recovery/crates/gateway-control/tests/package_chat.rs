//! B-type package chat end to end: a package whose loader fetch signs a request
//! to a local mock upstream; the gateway runs it in the isolated Node host and
//! forwards the answer. Proves the plugin owns the request, not the gateway.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn host_binary() -> std::path::PathBuf {
    let exe = std::env::current_exe().unwrap();
    let debug = exe.parent().unwrap().parent().unwrap();
    debug.join(format!(
        "gateway-provider-host{}",
        std::env::consts::EXE_SUFFIX
    ))
}

fn tarball_files(files: &[(&str, &str)]) -> Vec<u8> {
    let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut b = tar::Builder::new(enc);
    for (name, source) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(source.len() as u64);
        h.set_mode(0o644);
        h.set_entry_type(tar::EntryType::Regular);
        b.append_data(&mut h, format!("package/{name}"), source.as_bytes())
            .unwrap();
    }
    let mut enc = b.into_inner().unwrap();
    enc.flush().unwrap();
    enc.finish().unwrap()
}

/// A package's `exports["."]` may be a helper for another host (OpenCode 2.x)
/// while its plugin factories live in `main`. The host must try every declared
/// entry, not only the first: loading the helper alone left the plugin absent
/// and every request failed with "provider not found" / no base URL.
#[test]
fn a_plugin_is_found_in_main_when_exports_is_a_helper() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node unavailable; skipping");
        return;
    }
    let host = host_binary();
    if !host.is_file() {
        eprintln!("host missing; skipping");
        return;
    }
    let files = [
        (
            "package.json",
            r#"{"name":"demo-entries","version":"0.1.0","main":"./index.mjs","exports":{".":"./helper.mjs"}}"#,
        ),
        (
            "helper.mjs",
            r#"// OpenCode 2.x helper: a default object, no plugin factory.
export default { id: "demo-entries", setup() {} };
"#,
        ),
        (
            "index.mjs",
            r#"export const Demo = async () => ({
  provider: { id: "demo" },
  config: async (cfg) => { cfg.provider.demo = { api: "http://127.0.0.1:9" }; },
  auth: {
    methods: [],
    loader: async () => ({
      baseURL: "http://127.0.0.1:9",
      // A stub fetch: what matters is that the plugin was found and its loader
      // used, not that a socket opened.
      fetch: async () => new Response(JSON.stringify({
        choices: [{ message: { role: "assistant", content: "pong" }, finish_reason: "stop" }]
      }), { status: 200, headers: { "content-type": "application/json" } }),
    }),
  },
});
"#,
        ),
    ];
    let req = json!({
        "id": 1, "cmd": "chat", "tarball": STANDARD.encode(tarball_files(&files)),
        "provider_id": "demo", "auth": { "type": "api", "key": "k" },
        "request": { "path": "/chat/completions", "body": { "model": "m", "messages": [] } },
    });
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    writeln!(stdin, "{req}").unwrap();
    stdin.flush().ok();
    drop(stdin);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_secs(30)).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    let value: Value = serde_json::from_str(line.trim()).expect("one JSON answer");
    assert_eq!(value["ok"], true, "{value}");
    assert!(
        value["body"]
            .as_str()
            .is_some_and(|body| body.contains("pong")),
        "{value}"
    );
}

/// A model's own `api.url` decides the chat URL when the loader returns
/// `baseURL: ""` (WorkBuddy serves chats at `<endpoint>/v2`). Falling back to
/// the provider-wide base sent `/chat/completions` and the vendor answered 400.
#[test]
fn a_model_api_url_beats_the_provider_base_when_the_loader_names_none() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node unavailable; skipping");
        return;
    }
    let host = host_binary();
    if !host.is_file() {
        eprintln!("host missing; skipping");
        return;
    }
    let files = [
        (
            "package.json",
            r#"{"name":"demo-model-api","version":"0.1.0","main":"./index.mjs"}"#,
        ),
        (
            "index.mjs",
            r#"export const Demo = async () => ({
  provider: { id: "demo" },
  config: async (cfg) => {
    cfg.provider.demo = {
      api: "http://127.0.0.1:9",
      models: { m: { api: { id: "m", url: "http://127.0.0.1:9/v2" } } },
    };
  },
  auth: {
    methods: [],
    loader: async () => ({
      baseURL: "",
      fetch: async (url) => new Response(JSON.stringify({
        choices: [{ message: { role: "assistant", content: String(url) }, finish_reason: "stop" }]
      }), { status: 200, headers: { "content-type": "application/json" } }),
    }),
  },
});
"#,
        ),
    ];
    let req = json!({
        "id": 1, "cmd": "chat", "tarball": STANDARD.encode(tarball_files(&files)),
        "provider_id": "demo", "auth": { "type": "api", "key": "k" },
        "request": { "path": "/chat/completions", "body": { "model": "m", "messages": [] } },
    });
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    writeln!(stdin, "{req}").unwrap();
    stdin.flush().ok();
    drop(stdin);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_secs(30)).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    let value: Value = serde_json::from_str(line.trim()).expect("one JSON answer");
    assert_eq!(value["ok"], true, "{value}");
    assert!(
        value["body"]
            .as_str()
            .is_some_and(|body| body.contains("/v2/chat/completions")),
        "the model api.url must prefix the path: {value}"
    );
}

fn tarball(source: &str) -> Vec<u8> {
    let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut b = tar::Builder::new(enc);
    let mut h = tar::Header::new_gnu();
    h.set_size(source.len() as u64);
    h.set_mode(0o644);
    h.set_entry_type(tar::EntryType::Regular);
    b.append_data(&mut h, "package/index.mjs", source.as_bytes())
        .unwrap();
    let mut enc = b.into_inner().unwrap();
    enc.flush().unwrap();
    enc.finish().unwrap()
}

/// `input.magpie.load` is magpie's "how busy is this model" report.
///
/// It must reach the gateway **without** touching the frame stream: a report
/// smuggled into stdout would be read as a chat frame. The fixture also pins the
/// argument contract (non-numbers dropped, the provider name required).
/// `input.magpie.load` is magpie's "how busy is this model" report.
///
/// It must reach the gateway **without** touching the frame stream: a report
/// smuggled into stdout would be read as a chat frame. The upstream here is a
/// released port, so the call fails fast — the reports are written before the
/// request leaves, which is what this test is about. The fixture also pins the
/// argument contract (non-numbers dropped, the provider name required).
#[test]
fn a_package_load_report_travels_on_stderr_not_in_the_answer() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node unavailable; skipping");
        return;
    }
    let host = host_binary();
    if !host.is_file() {
        eprintln!("host missing; skipping");
        return;
    }
    // A port nothing listens on: the fetch fails immediately, which is enough to
    // prove the reports were written before the request went out.
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };

    let src = format!(
        r#"
export const P = async (input) => {{
  // Reported from the factory, the way magpie's own example does it.
  input.magpie.load("demo", {{ m: 150, gone: null, bad: "x" }}, {{ account: "a1" }});
  let threw = 0;
  try {{ input.magpie.load(1, {{}}); }} catch {{ threw = 1; }}
  input.magpie.load("demo", {{ typed_ok: threw }});
  return {{
    provider: {{ id: "demo" }},
    config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
    auth: {{
      methods: [],
      loader: async (getAuth, loaderInput) => {{
        // …and from the loader, which is what runs per request.
        loaderInput.magpie.load("demo", {{ m: 120 }});
        return {{ baseURL: "http://127.0.0.1:{port}", fetch: async (url, init) => fetch(url, init) }};
      }},
    }},
  }};
}};
"#
    );
    let req = json!({
        "id": 1, "cmd": "chat", "tarball": STANDARD.encode(tarball(&src)),
        "provider_id": "demo", "auth": { "type": "oauth", "access": "t" },
        "request": { "path": "/chat/completions", "body": { "model": "m", "messages": [] } },
    });
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    writeln!(stdin, "{req}").unwrap();
    stdin.flush().ok();
    // Closing the host's input lets it exit after this one request and close both
    // pipes; nothing is killed mid-write.
    drop(stdin);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_secs(20)).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    // Line by line with a deadline rather than to EOF: a grandchild can outlive
    // the host and hold the write end open. Everything under test was written
    // before the request went out.
    let (tx_err, rx_err) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx_err.send(line).is_err() {
                break;
            }
        }
    });
    let mut errors = String::new();
    while let Ok(line) = rx_err.recv_timeout(Duration::from_secs(5)) {
        errors.push_str(&line);
        errors.push('\n');
    }

    // The host answered (with the fetch failure) and no report entered the frame.
    let v: Value = serde_json::from_str(line.trim()).unwrap_or(Value::Null);
    assert!(v.get("ok").is_some(), "stdout={line:?} stderr={errors:?}");
    assert!(
        !line.contains("GW-LOAD"),
        "a report entered the frame stream: {line}"
    );

    let reports: Vec<Value> = errors
        .lines()
        .filter_map(|line| line.strip_prefix("GW-LOAD "))
        .filter_map(|payload| serde_json::from_str(payload).ok())
        .collect();
    assert_eq!(reports.len(), 3, "one report per call: {errors}");
    // The first report's contract: percent kept, null kept as unknown, a string
    // dropped, the account passed through.
    assert_eq!(reports[0]["provider"], "demo");
    assert_eq!(reports[0]["loads"]["m"], 150);
    assert!(reports[0]["loads"]["gone"].is_null());
    assert!(reports[0]["loads"].get("bad").is_none(), "{errors}");
    assert_eq!(reports[0]["account"], "a1");
    // A non-string provider was refused rather than silently accepted.
    assert_eq!(reports[1]["loads"]["typed_ok"], 1, "{errors}");
    // A second report replaces the first (the loader's 120 wins).
    assert_eq!(reports[2]["loads"]["m"], 120);
}

#[test]
fn a_package_stream_forwards_sse_frames_in_order_and_done() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node unavailable; skipping");
        return;
    }
    let host = host_binary();
    if !host.is_file() {
        eprintln!("host missing; skipping");
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let body = concat!(
                r#"data: {"choices":[{"delta":{"content":"one"}}]}"#,
                "\n\n",
                r#"data: {"choices":[{"delta":{"content":"two"},"finish_reason":"stop"}]}"#,
                "\n\n",
                "data: [DONE]\n\n"
            );
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body.as_bytes());
        }
    });
    let src = format!(
        r#"
export const P = async () => ({{
  provider: {{ id: "demo" }},
  config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
  auth: {{ methods: [], loader: async () => ({{
    baseURL: "http://127.0.0.1:{port}",
    fetch: async (url, init) => fetch(url, init),
  }}) }},
}});
"#
    );
    let req = json!({
        "id": 1, "cmd": "chat", "tarball": STANDARD.encode(tarball(&src)),
        "provider_id": "demo", "auth": { "type": "api", "key": "k" },
        "request": { "path": "/chat/completions", "body": { "model": "m", "stream": true, "messages": [] } },
    });
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    writeln!(stdin, "{req}").unwrap();
    stdin.flush().unwrap();
    drop(stdin);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut lines: Vec<String> = Vec::new();
    let mut saw_done = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    // Read frame by frame until the host says done: one chunk per frame, and the
    // check is made on the frame just received rather than by rescanning.
    while lines.len() < 64 && !saw_done {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match rx.recv_timeout(remaining) {
            Ok(line) => {
                saw_done = serde_json::from_str::<Value>(&line)
                    .ok()
                    .and_then(|value| value.get("done").and_then(Value::as_bool))
                    .unwrap_or(false);
                lines.push(line);
            }
            // Deadline reached, or the host stopped writing without a terminal
            // frame: either way the assertion below reports what arrived.
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = server.join();
    // The host frames: one header, one or more chunks, one done. A mock that
    // writes its whole body at once arrives as a single chunk, so the order of
    // the SSE events inside the concatenated stream is what the assertion is
    // about — not the chunk boundaries.
    assert!(saw_done, "the host never sent a terminal frame: {lines:?}");
    assert!(lines.len() >= 3, "stream header, chunk(s) and done: {lines:?}");
    let values: Vec<Value> = lines
        .iter()
        .map(|line| serde_json::from_str(line).expect("host frame JSON"))
        .collect();
    assert_eq!(values[0]["ok"], true, "{values:?}");
    assert_eq!(values[0]["stream"], true, "{values:?}");
    assert_eq!(values[0]["contentType"], "text/event-stream", "{values:?}");
    assert_eq!(values[values.len() - 1]["done"], true, "{values:?}");
    let streamed: String = values
        .iter()
        .filter_map(|frame| frame["chunk"].as_str())
        .collect();
    let one = streamed.find("one").expect("first event forwarded");
    let two = streamed.find("two").expect("second event forwarded");
    assert!(one < two, "events keep their order: {streamed}");
    assert!(streamed.contains("[DONE]"), "the terminator is forwarded: {streamed}");
}

/// What a direct host run can prove about a vanished downstream.
///
/// The real HTTP disconnect belongs to the gateway: when the client goes away
/// the frame receiver is dropped, `package_chat`'s pump stops and it kills the
/// host. Here the host's own stdout is the only downstream, so the claim is
/// narrower and checkable: frames keep arriving from the upstream, and once the
/// pipe is closed the host must stop instead of pumping into nothing, releasing
/// the upstream connection — the mock reads EOF, it never closes first.
///
/// An exit code alone would be a false positive (a broken pipe can also end a
/// host that did nothing wrong), so the assertion is the EOF the mock observes.
#[test]
fn a_package_stream_stops_when_its_downstream_pipe_is_gone() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node unavailable; skipping");
        return;
    }
    let host = host_binary();
    if !host.is_file() {
        eprintln!("host missing; skipping");
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (outcome_tx, outcome_rx) = mpsc::channel::<&'static str>();
    let server = std::thread::spawn(move || {
        let outcome = serve_stream_and_watch_for_eof(listener);
        let _ = outcome_tx.send(outcome);
    });
    let src = format!(
        r#"
export const P = async () => ({{
  provider: {{ id: "demo" }},
  config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
  auth: {{ methods: [], loader: async () => ({{
    baseURL: "http://127.0.0.1:{port}",
    fetch: async (url, init) => fetch(url, init),
  }}) }},
}});
"#
    );
    let req = json!({
        "id": 1, "cmd": "chat", "tarball": STANDARD.encode(tarball(&src)),
        "provider_id": "demo", "auth": { "type": "api", "key": "k" },
        "request": { "path": "/chat/completions", "body": { "model": "m", "stream": true, "messages": [] } },
    });
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    writeln!(stdin, "{req}").unwrap();
    stdin.flush().unwrap();
    drop(stdin);
    let mut reader = BufReader::new(stdout);
    let mut header = String::new();
    reader.read_line(&mut header).expect("host emits a header");
    assert!(header.contains("\"stream\":true"), "{header}");
    let mut first = String::new();
    let read = reader.read_line(&mut first).expect("first frame");
    assert!(read > 0, "the client received the first frame");
    assert!(first.contains("tick0"), "{first}");
    // Downstream disappears here. Later frames have nowhere to go, so a host
    // that kept pumping would keep the upstream socket open.
    drop(reader);

    let deadline = std::time::Instant::now() + Duration::from_secs(12);
    let mut exit = None;
    while std::time::Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit = Some(status);
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break,
        }
    }
    let outcome = outcome_rx.recv_timeout(Duration::from_secs(10));
    if exit.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = server.join();

    assert_eq!(
        outcome.ok(),
        Some("peer-closed"),
        "the upstream connection must be released once the downstream is gone \
         (host exit: {exit:?})"
    );
    let status = exit.expect("the host stops writing into a closed pipe");
    assert!(
        !status.success(),
        "a broken downstream pipe is not a clean finish: {status}"
    );
}

/// Serve one SSE answer, frame by frame, and report how the peer ended.
///
/// Frames keep coming so a host that is still running has to write into the
/// closed pipe. Every iteration also probes the socket: only the peer closing
/// produces a zero-length read, and a read timeout means the connection is
/// still open.
fn serve_stream_and_watch_for_eof(listener: std::net::TcpListener) -> &'static str {
    let Ok((mut stream, _)) = listener.accept() else {
        return "no-connection";
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(150)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let mut headers = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        if headers.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
    }
    if stream
        .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n")
        .is_err()
    {
        return "header-failed";
    }
    for index in 0..20 {
        let frame = format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":\"tick{index}\"}}}}]}}\n\n"
        );
        if stream.write_all(frame.as_bytes()).is_err() {
            return "write-failed";
        }
        let mut probe = [0u8; 64];
        match std::io::Read::read(&mut stream, &mut probe) {
            // Only the peer closing produces a zero-length read; a read timeout
            // means the connection is still open.
            Ok(0) => return "peer-closed",
            Ok(_) => {}
            Err(error) => {
                let kind = error.kind();
                if kind != std::io::ErrorKind::WouldBlock && kind != std::io::ErrorKind::TimedOut {
                    return "peer-closed";
                }
            }
        }
    }
    "still-open"
}

#[test]
fn a_package_loader_fetch_signs_and_returns_the_upstream_answer() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node unavailable; skipping");
        return;
    }
    let host = host_binary();
    if !host.is_file() {
        eprintln!("host missing; skipping");
        return;
    }

    // A local mock upstream that echoes a fixed completion.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let mut content_len = 0usize;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    content_len = v.trim().parse().unwrap_or(0);
                }
                if line == "\r\n" || line == "\n" {
                    break;
                }
            }
            // Drain the request body so the client's write completes.
            let mut body_buf = vec![0u8; content_len];
            if content_len > 0 {
                let _ = std::io::Read::read_exact(&mut reader, &mut body_buf);
            }
            let body = r#"{"id":"x","object":"chat.completion","choices":[{"message":{"role":"assistant","content":"hi from package"},"finish_reason":"stop"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    // The package's loader returns a fetch that posts to the mock origin.
    let src = format!(
        r#"
export const P = async ({{ client }}) => ({{
  provider: {{ id: "demo" }},
  config: async (cfg) => {{ cfg.provider.demo = {{ api: "http://127.0.0.1:{port}" }}; }},
  auth: {{
    methods: [],
    loader: async (getAuth) => ({{
      baseURL: "http://127.0.0.1:{port}",
      fetch: async (url, init) => fetch(url, init),
    }}),
  }},
}});
"#
    );
    let req = json!({
        "id": 1, "cmd": "chat", "tarball": STANDARD.encode(tarball(&src)),
        "provider_id": "demo", "auth": { "type": "oauth", "access": "t" },
        "request": { "path": "/chat/completions", "body": { "model": "m", "messages": [] } },
    });
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    writeln!(stdin, "{req}").unwrap();
    stdin.flush().ok();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_secs(30)).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    let _ = server.join();
    let v: Value = serde_json::from_str(line.trim()).unwrap_or(Value::Null);
    // The host forwards the runner's own frame (no extra wrapper), so a
    // one-shot answer arrives as {ok,status,contentType,body}.
    assert_eq!(v["ok"], true, "{line}");
    assert_eq!(v["status"], 200, "{line}");
    assert!(
        v["body"].as_str().unwrap().contains("hi from package"),
        "{line}"
    );
}
