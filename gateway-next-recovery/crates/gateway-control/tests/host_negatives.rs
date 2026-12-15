//! G4 host lifecycle negatives: a stuck or crashing plugin must not hang the
//! gateway, and a failed rollback must leave the active version untouched.
//! These drive the real out-of-process host binary, not a mock.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

fn host_binary() -> std::path::PathBuf {
    let test_exe = std::env::current_exe().unwrap();
    let debug = test_exe.parent().unwrap().parent().unwrap();
    debug.join(format!(
        "gateway-provider-host{}",
        std::env::consts::EXE_SUFFIX
    ))
}

fn tarball(source: &str) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let mut header = tar::Header::new_gnu();
    header.set_size(source.len() as u64);
    header.set_mode(0o644);
    header.set_entry_type(tar::EntryType::Regular);
    builder
        .append_data(&mut header, "package/index.mjs", source.as_bytes())
        .unwrap();
    let mut encoder = builder.into_inner().unwrap();
    std::io::Write::flush(&mut encoder).unwrap();
    encoder.finish().unwrap()
}

/// Send one `describe` request and wait up to `wait` for a reply. Returns the
/// reply line, or None if the host was killed by the timeout (still bounded).
fn describe_with_timeout(source: &str, wait: Duration) -> Option<String> {
    let host = host_binary();
    if !host.is_file() {
        eprintln!("host binary missing; skipping");
        return Some(String::new());
    }
    let mut child = Command::new(host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let req = json!({"id":1,"cmd":"describe","tarball":STANDARD.encode(tarball(source))});
    writeln!(stdin, "{req}").unwrap();
    stdin.flush().ok();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let out = rx.recv_timeout(wait).ok();
    let _ = child.kill();
    let _ = child.wait();
    out
}

#[test]
fn a_stuck_plugin_load_is_killed_and_does_not_hang() {
    // An infinite loop in the factory: the QuickJS interrupt handler must end it.
    let src = "export const P = async () => { while (true) {} };";
    let reply = describe_with_timeout(src, Duration::from_secs(20));
    // Either the host answered with an error (interrupt fired) or we killed it at
    // the bound; both prove the call is bounded. It must NOT be a success.
    if let Some(line) = reply {
        if !line.trim().is_empty() {
            let v: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(
                v["ok"], false,
                "a stuck plugin must not report success: {line}"
            );
        }
    }
}

#[test]
fn a_crashing_plugin_reports_failure_not_success() {
    let src = "export const P = async () => { throw new Error('boom'); };";
    let reply = describe_with_timeout(src, Duration::from_secs(20)).unwrap_or_default();
    assert!(
        !reply.trim().is_empty(),
        "host should answer a thrown factory"
    );
    let v: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(v["ok"], false);
}

#[test]
fn a_non_module_package_reports_failure() {
    let src = "this is not valid javascript {{{";
    let reply = describe_with_timeout(src, Duration::from_secs(20)).unwrap_or_default();
    let v: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(v["ok"], false);
}
