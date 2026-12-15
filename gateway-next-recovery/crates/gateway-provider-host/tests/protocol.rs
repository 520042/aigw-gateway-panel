//! Protocol and sandbox tests for the out-of-process provider host.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
};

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
    encoder.flush().unwrap();
    encoder.finish().unwrap()
}

fn run_host(tarball: &[u8]) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gateway-provider-host"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn host");
    let mut stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    writeln!(
        stdin,
        "{}",
        json!({
            "id": 1,
            "cmd": "describe",
            "tarball": STANDARD.encode(tarball),
        })
    )
    .unwrap();
    stdin.flush().unwrap();
    let response = stdout.lines().next().expect("response").unwrap();
    writeln!(stdin, "{}", json!({"id": 2, "cmd": "shutdown"})).unwrap();
    stdin.flush().unwrap();
    let _ = child.wait();
    serde_json::from_str(&response).expect("json response")
}

const DEMO: &str = r#"
if (typeof process !== "undefined" || typeof require !== "undefined") {
  throw new Error("sandbox leaked process/require");
}
export const DemoPlugin = async () => ({
  config: async (cfg) => {
    cfg.provider ??= {};
    cfg.provider.demo ??= {
      name: "Demo Provider",
      api: "https://api.example.invalid/v1",
      models: {
        "m-one": {
          name: "M One",
          limit: { context: 1000, output: 100 },
          reasoning: true,
          modalities: { input: ["text", "image"], output: ["text"] }
        },
        "m-two": {}
      }
    };
  }
});
"#;

#[test]
fn describe_returns_provider_config_and_models() {
    let response = run_host(&tarball(DEMO));
    assert_eq!(response["ok"], true, "{response}");
    let provider = &response["provider"];
    assert_eq!(provider["id"], "demo");
    assert_eq!(provider["name"], "Demo Provider");
    assert_eq!(provider["base_url"], "https://api.example.invalid/v1");
    let models = provider["models"].as_array().unwrap();
    assert_eq!(models.len(), 2);
    let one = models.iter().find(|model| model["id"] == "m-one").unwrap();
    assert_eq!(one["name"], "M One");
    assert_eq!(one["context_window"], 1000);
    assert_eq!(one["max_output_tokens"], 100);
    assert_eq!(one["modalities"], json!(["image", "text"]));
    assert_eq!(one["reasoning"], true);
}

#[test]
fn invalid_or_hostile_packages_are_rejected() {
    let response = run_host(b"not a gzip tarball");
    assert_eq!(response["ok"], false, "{response}");
    assert!(
        response["error"].as_str().unwrap().contains("gzip"),
        "{response}"
    );

    let leak = r#"
export const BadPlugin = async () => { process.exit(1) };
"#;
    let response = run_host(&tarball(leak));
    assert_eq!(response["ok"], false, "{response}");
    // The host stayed alive and returned an error: `process.exit(1)` never ran.
    assert!(
        !response["error"].as_str().unwrap().is_empty(),
        "{response}"
    );
}
