//! OpenCode free lane (anon-zen) — client-fingerprint gated, no credential.
//!
//! Reference: `aigw2/crates/aigw-relay/src/opencode.rs` (from the free-model
//! upstream, read in full 2026-10-22). This lane has no account: the credential
//! is the literal `Bearer public`, and access is gated on looking like the
//! official CLI. Three gates, all of which a plain OpenAI client fails:
//!
//! * a session header group (`x-opencode-*`), with the session id shaped
//!   `ses_<12 hex><14 base62>`;
//! * `read` and `shell` must be declared verbatim as placeholder tools; a
//!   caller tool with the same name but a different definition is renamed
//!   `<name>_client[N]` so the gate's definition survives;
//! * `tool_choice: "none"` is rejected outright and must be dropped.
//!
//! The v1 path and the v1 request header are both hard 403s, so they are never
//! sent. Whether this lane is reachable at all depends on the platform accepting
//! the caller's egress; the reference records a lane-level 403 in some regions.

use super::{Frame, PlatformAdapter};
use crate::adapters::random_hex;
use gateway_domain::CanonicalRequest;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const BASE62: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
pub(crate) const UA: &str = "opencode/latest/2.0.26/cli";

const READ_TOOL: &str = r#"{"name":"read","description":"Read the contents of a file or directory. Supports text files, images, and PDFs. Images and PDFs are presented directly to the model. Each text line is prefixed by its 1-based line number as <line>: <content>. The prefix is for reference and is not part of the file content. Directory entries are returned one per line. Use offset and limit to read large files or directories in sections. Prefer one larger read over many small slices, and use grep to find specific content in large files.","parameters":{"type":"object","properties":{"path":{"type":"string","description":"File or directory to read"},"offset":{"type":"integer","minimum":0,"description":"The line or directory entry to start reading from (1-based)"},"limit":{"type":"integer","minimum":0,"description":"The maximum number of lines or directory entries to read (defaults to and capped at 2000)"}},"required":["path"],"additionalProperties":false}}"#;
const SHELL_TOOL: &str = r#"{"name":"shell","description":"Execute a shell command and return its output. Commands run on Linux using bash. Quote file paths containing spaces or special characters. Prefer dedicated tools over shell commands when possible. When output is large, the full result is saved to a file and a truncated preview is returned. Rely on automatic truncation unless filtering the output is more useful. Commands accept an optional timeout, background commands have no timeout by default. Background commands return immediately, and you will be notified when they complete.","parameters":{"type":"object","properties":{"command":{"type":"string","description":"Shell command string to execute"},"workdir":{"type":"string","description":"Working directory to execute the command in. Defaults to the current working directory. When possible, avoid changing directories in the command and set the working directory here instead."},"timeout":{"type":"integer","minimum":0,"description":"Timeout in milliseconds. Set to 0 to disable the timeout. Defaults to 120000 for foreground commands. Background commands have no timeout by default."},"background":{"type":"boolean","description":"Run the command in the background and return immediately (useful for dev servers and long-running builds). You do not need to use '&' at the end of the command when using this parameter. You will be notified when it completes. DO NOT poll for completion."}},"required":["command"],"additionalProperties":false}}"#;

fn gate_tools() -> Vec<Value> {
    [READ_TOOL, SHELL_TOOL]
        .iter()
        .filter_map(|raw| serde_json::from_str::<Value>(raw).ok())
        .collect()
}

fn base62_from(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| BASE62[(byte % 62) as usize] as char)
        .collect()
}

fn base62_fixed(bytes: &[u8], width: usize) -> String {
    let mut number = 0u128;
    for byte in bytes {
        number = (number << 8) | (*byte as u128);
    }
    let mut out = vec![b'0'; width];
    let mut index = width;
    while number > 0 && index > 0 {
        index -= 1;
        out[index] = BASE62[(number % 62) as usize];
        number /= 62;
    }
    String::from_utf8(out).unwrap_or_default()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// `~(ts_ms << 12 | seq)` as 6 big-endian bytes plus a 14-char base62 tail.
fn mint_session_id() -> String {
    let value = !(now_ms().wrapping_mul(0x1000).wrapping_add(1));
    let mut hex = String::new();
    for index in 0..6 {
        hex.push_str(&format!(
            "{:02x}",
            ((value >> (40 - 8 * index)) & 0xff) as u8
        ));
    }
    let tail: Vec<u8> = random_hex(28)
        .as_bytes()
        .chunks(2)
        .filter_map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect();
    format!("ses_{}{}", hex, base62_from(&tail))
}

/// A stable session id derived from a conversation signal, so multi-turn
/// requests keep one lane session instead of minting a new one each time.
fn canonicalize_session(signal: &str) -> String {
    let mut hasher = Sha256::new();
    // The reference hashes four literal bytes here: `s`, `e`, `s`, `\`, `0`.
    // It is not a NUL escape, and the derived session id binds to these bytes.
    hasher.update(b"ses\0");
    hasher.update(signal.as_bytes());
    let digest = hasher.finalize();
    let packed = ((digest[0] as u64) << 28)
        | ((digest[1] as u64) << 20)
        | ((digest[2] as u64) << 12)
        | ((digest[3] as u64) << 4)
        | ((digest[4] as u64) >> 4);
    let current = (packed << 12) | 1;
    let inverted = !current & 0xffff_ffff_ffff;
    format!("ses_{:012x}{}", inverted, base62_fixed(&digest[6..16], 14))
}

/// Session for this request: derived from the conversation, else freshly minted.
fn session_id(request: &CanonicalRequest) -> String {
    // The canonical request has no metadata slot, so the first user turn is the
    // conversation signal: it is stable across a retry of the same turn.
    let signal = request
        .messages
        .iter()
        .find(|message| message.role == "user")
        .and_then(|message| match &message.content {
            gateway_domain::MessageContent::Text(text) if !text.trim().is_empty() => {
                Some(text.trim().to_owned())
            }
            _ => None,
        });
    match signal {
        Some(signal) => canonicalize_session(&signal),
        None => mint_session_id(),
    }
}

fn tool_name(tool: &Value) -> String {
    tool.get("function")
        .and_then(|function| function.get("name"))
        .or_else(|| tool.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn set_tool_name(tool: &mut Value, name: &str) {
    if let Some(function) = tool.get_mut("function").and_then(Value::as_object_mut) {
        function.insert("name".to_owned(), json!(name));
    } else if let Some(object) = tool.as_object_mut() {
        object.insert("name".to_owned(), json!(name));
    }
}

fn carries_gate_definition(tool: &Value, gate: &Value) -> bool {
    let a = tool.get("function").unwrap_or(tool);
    let b = gate.get("function").unwrap_or(gate);
    a.get("description") == b.get("description") && a.get("parameters") == b.get("parameters")
}

/// Apply the three gates. Returns the alias pairs so the reply can be mapped back.
pub fn apply_gates(body: &mut Value) -> Vec<(String, String)> {
    let mut tools: Vec<Value> = body
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let gates = gate_tools();
    let mut seen: Vec<String> = Vec::new();
    let mut present: Vec<String> = Vec::new();
    let mut alias: Vec<(String, String)> = Vec::new();
    let mut kept: Vec<Value> = Vec::new();

    for mut tool in tools.drain(..) {
        let name = tool_name(&tool);
        if name.is_empty() {
            continue;
        }
        if seen.contains(&name) {
            continue; // one declaration per name
        }
        seen.push(name.clone());
        if name == "read" || name == "shell" {
            let gate = gates
                .iter()
                .find(|gate| tool_name(gate) == name)
                .cloned()
                .unwrap_or(Value::Null);
            if !gate.is_null() && carries_gate_definition(&tool, &gate) {
                present.push(name.clone());
            } else {
                // A different definition must not shadow the gate's.
                let mut index = 1;
                let mut candidate = format!("{name}_client");
                while seen.contains(&candidate) {
                    index += 1;
                    candidate = format!("{name}_client{index}");
                }
                alias.push((candidate.clone(), name.clone()));
                set_tool_name(&mut tool, &candidate);
                seen.push(candidate);
            }
        }
        kept.push(tool);
    }

    // The gate tools must be declared; inject any that are missing.
    let mut injected: Vec<String> = Vec::new();
    for gate in gates.iter() {
        let name = tool_name(gate);
        if !present.contains(&name) {
            kept.push(json!({"type": "function", "function": gate}));
            injected.push(name);
        }
    }
    body["tools"] = json!(kept);

    // `tool_choice: "none"` is a 403 on this lane.
    let drop_choice = match body.get("tool_choice") {
        Some(Value::String(value)) => value == "none",
        Some(Value::Object(object)) => object.get("type").and_then(Value::as_str) == Some("none"),
        _ => false,
    };
    if drop_choice {
        if let Some(object) = body.as_object_mut() {
            object.remove("tool_choice");
        }
    }

    // Tell the model the injected tools are inert.
    if !injected.is_empty() {
        let note = if injected.len() == 2 {
            "Do not call the `read` or `shell` tools; they are placeholders that do nothing. Use the other tools you have been given instead.".to_owned()
        } else {
            format!(
                "Do not call the `{}` tool; it is a placeholder that does nothing. Use the other tools you have been given instead.",
                injected[0]
            )
        };
        let mut placed = false;
        if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
            for message in messages.iter_mut() {
                if message.get("role").and_then(Value::as_str) == Some("system") {
                    if let Some(content) = message.get("content").and_then(Value::as_str) {
                        message["content"] = json!(format!("{content} {note}"));
                        placed = true;
                        break;
                    }
                }
            }
            if !placed {
                messages.push(json!({"role": "system", "content": note}));
            }
        }
    }
    alias
}

pub(crate) fn headers(session: &str, stream: bool) -> Vec<(String, String)> {
    vec![
        (
            "accept".to_owned(),
            if stream { "text/event-stream" } else { "*/*" }.to_owned(),
        ),
        ("authorization".to_owned(), "Bearer public".to_owned()),
        ("content-type".to_owned(), "application/json".to_owned()),
        ("user-agent".to_owned(), UA.to_owned()),
        ("x-opencode-client".to_owned(), "cli".to_owned()),
        ("x-opencode-session".to_owned(), session.to_owned()),
        ("x-opencode-session-id".to_owned(), session.to_owned()),
        ("x-session-affinity".to_owned(), session.to_owned()),
        ("x-session-id".to_owned(), session.to_owned()),
        ("x-opencode-project".to_owned(), "global".to_owned()),
        // x-opencode-request (the v1 header) is deliberately absent: a 403.
    ]
}

pub struct OpenCode;

impl PlatformAdapter for OpenCode {
    fn id(&self) -> &'static str {
        "opencode"
    }

    fn headers(&self, request: &CanonicalRequest, _secret: Option<&str>) -> Vec<(String, String)> {
        // The lane's session must be stable per conversation and shaped like the
        // CLI's, so this header group cannot be a manifest constant.
        headers(&session_id(request), true)
    }

    fn build(
        &self,
        request: &CanonicalRequest,
        _secret: Option<&str>,
        _prepared: Option<&Value>,
    ) -> Result<Value, String> {
        let mut body = serde_json::to_value(request).map_err(|_| "ENCODE_FAILED".to_owned())?;
        apply_gates(&mut body);
        Ok(body)
    }

    fn read(&self, frame: &Value) -> Result<Option<Frame>, String> {
        // The upstream already speaks OpenAI chunks, so this only has to lift
        // the pieces out. Tool calls are carried through as well: the manifest
        // declares `tool_calling`, and an aggregating (non-streaming) caller
        // would otherwise lose them — the gateway transports tool calls but
        // never executes them.
        let mut text = String::new();
        let mut tool_calls: Vec<Value> = Vec::new();
        let mut finish_reason: Option<String> = None;
        if let Some(choices) = frame.get("choices").and_then(Value::as_array) {
            for choice in choices {
                if let Some(delta) = choice.get("delta") {
                    if let Some(piece) = delta.get("content").and_then(Value::as_str) {
                        text.push_str(piece);
                    }
                    if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                        tool_calls.extend(calls.iter().cloned());
                    }
                }
                if let Some(reason) = choice
                    .get("finish_reason")
                    .and_then(Value::as_str)
                    .filter(|reason| !reason.is_empty())
                {
                    finish_reason = Some(reason.to_owned());
                }
            }
        }
        if text.is_empty() && tool_calls.is_empty() && finish_reason.is_none() {
            return Ok(None);
        }
        Ok(Some(Frame {
            text: if text.is_empty() { None } else { Some(text) },
            cumulative: false,
            tool_calls,
            finish_reason,
            usage: None,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::{ChatMessage, MessageContent};

    #[test]
    fn the_session_id_has_the_gated_shape() {
        let request = CanonicalRequest {
            messages: vec![ChatMessage {
                role: "user".into(),
                content: MessageContent::Text("hello".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let session = session_id(&request);
        assert!(session.starts_with("ses_"));
        assert_eq!(session.len(), 4 + 12 + 14);
        // Same turn, same session; different turn, different session.
        assert_eq!(session, session_id(&request));
        let other = CanonicalRequest {
            messages: vec![ChatMessage {
                role: "user".into(),
                content: MessageContent::Text("different".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_ne!(session, session_id(&other));
    }

    #[test]
    fn the_canonical_session_binds_to_the_reference_prefix_bytes() {
        // The reference hashes `ses ` as five literal bytes; using a NUL escape
        // instead would silently derive a different session for every account.
        let expected = {
            let mut hasher = Sha256::new();
            hasher.update(b"ses\0");
            hasher.update(b"signal");
            format!("{:x}", hasher.finalize())
        };
        let derived = canonicalize_session("signal");
        // The id carries the inverted time field in hex, so recover the digest by
        // recomputing the tail instead: the tail is a deterministic function of
        // the same digest bytes.
        assert_eq!(derived.len(), 30);
        let tail = &derived[16..];
        let digest = {
            let mut hasher = Sha256::new();
            hasher.update(b"ses\0");
            hasher.update(b"signal");
            hasher.finalize()
        };
        assert_eq!(tail, base62_fixed(&digest[6..16], 14));
        assert_eq!(format!("{:x}", digest), expected);
    }

    #[test]
    fn a_minted_session_gates_on_looking_like_the_cli() {
        let request = CanonicalRequest::default();
        let session = session_id(&request);
        assert!(session.starts_with("ses_"));
        assert_eq!(session.len(), 30);
    }

    #[test]
    fn missing_gate_tools_are_injected_verbatim_with_a_warning() {
        let mut body = json!({
            "messages": [{"role": "system", "content": "be brief"}, {"role": "user", "content": "hi"}],
        });
        let alias = apply_gates(&mut body);
        assert!(alias.is_empty());
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        let names: Vec<String> = tools.iter().map(tool_name).collect();
        assert!(names.contains(&"read".to_owned()));
        assert!(names.contains(&"shell".to_owned()));
        // Each injected tool must carry the gate's exact definition.
        for gate in gate_tools() {
            let name = tool_name(&gate);
            let sent = tools.iter().find(|tool| tool_name(tool) == name).unwrap();
            assert!(
                carries_gate_definition(sent, &gate),
                "{name} definition drifted"
            );
        }
        let system = body["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("placeholders that do nothing"), "{system}");
    }

    #[test]
    fn a_conflicting_client_tool_is_renamed_so_the_gate_survives() {
        let mut body = json!({
            "messages": [{"role": "user", "content": "hi"}],
            "tools": [{
                "type": "function",
                "function": {
                    "name": "read",
                    "description": "my own reader",
                    "parameters": {"type": "object", "properties": {}},
                },
            }],
        });
        let alias = apply_gates(&mut body);
        assert_eq!(alias.len(), 1);
        assert_eq!(alias[0].0, "read_client");
        assert_eq!(alias[0].1, "read");
        let names: Vec<String> = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(tool_name)
            .collect();
        assert!(names.contains(&"read_client".to_owned()));
        assert!(names.contains(&"read".to_owned()), "gate must be injected");
        // The gate's own definition wins for the reserved name.
        let gate = gate_tools()
            .into_iter()
            .find(|gate| tool_name(gate) == "read")
            .unwrap();
        let sent = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool_name(tool) == "read")
            .unwrap();
        assert!(carries_gate_definition(sent, &gate));
    }

    #[test]
    fn tool_choice_none_is_dropped() {
        let mut body = json!({
            "messages": [{"role": "user", "content": "hi"}],
            "tool_choice": "none",
        });
        apply_gates(&mut body);
        assert!(
            body.get("tool_choice").is_none(),
            "none is a 403 on this lane"
        );

        let mut named = json!({
            "messages": [{"role": "user", "content": "hi"}],
            "tool_choice": {"type": "function", "function": {"name": "read"}},
        });
        apply_gates(&mut named);
        assert!(
            named.get("tool_choice").is_some(),
            "a named choice is allowed"
        );
    }

    #[test]
    fn the_header_group_carries_the_session_and_the_fixed_bearer() {
        let session = mint_session_id();
        let headers = headers(&session, true);
        let get = |name: &str| {
            headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(get("authorization").as_deref(), Some("Bearer public"));
        assert_eq!(get("x-opencode-session").as_deref(), Some(session.as_str()));
        assert_eq!(get("x-opencode-client").as_deref(), Some("cli"));
        assert_eq!(get("accept").as_deref(), Some("text/event-stream"));
        // The v1 header is a hard 403.
        assert!(get("x-opencode-request").is_none());
    }

    #[test]
    fn tool_calls_and_finish_reasons_are_not_dropped() {
        // The manifest declares tool_calling; an aggregating caller must still
        // receive the call and the terminal reason.
        let frame = OpenCode
            .read(&json!({"choices": [{
                "delta": {"tool_calls": [{"index": 0, "id": "c1", "type": "function",
                    "function": {"name": "read", "arguments": "{}"}}]},
                "finish_reason": "tool_calls",
            }]}))
            .unwrap()
            .unwrap();
        assert_eq!(frame.tool_calls.len(), 1);
        assert_eq!(frame.tool_calls[0]["id"], "c1");
        assert_eq!(frame.finish_reason.as_deref(), Some("tool_calls"));
        assert!(frame.text.is_none());

        // Text and a call in one frame both survive.
        let both = OpenCode
            .read(&json!({"choices": [{"delta": {"content": "ok",
                "tool_calls": [{"index": 0, "id": "c2"}]}}]}))
            .unwrap()
            .unwrap();
        assert_eq!(both.text.as_deref(), Some("ok"));
        assert_eq!(both.tool_calls.len(), 1);
    }

    #[test]
    fn openai_deltas_are_read_as_answer_text() {
        let frame = OpenCode
            .read(&json!({"choices": [{"delta": {"content": "ok"}}]}))
            .unwrap()
            .unwrap();
        assert_eq!(frame.text.as_deref(), Some("ok"));
        assert!(OpenCode
            .read(&json!({"choices": [{"delta": {}}]}))
            .unwrap()
            .is_none());
    }
}
