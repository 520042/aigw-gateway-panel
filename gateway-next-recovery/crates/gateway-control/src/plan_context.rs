//! What a route group needs to know about *this* request.
//!
//! A group's strategy alone cannot answer "is this a long turn", "does it carry
//! an image", "how hard does the caller want the model to think", or "is this
//! the same conversation as last time". These are read once, from the caller's
//! own bytes and headers, before routing; the plan uses them for rules and
//! session affinity and never sends them upstream.
//!
//! Two honesty rules:
//!
//! * the length of a turn is an **estimate** (roughly four characters per token),
//!   because the gateway does not tokenize; the console labels it as such;
//! * an effort the caller did not state is `None`, never a guessed level.

use axum::http::HeaderMap;
use gateway_domain::CanonicalRequest;
use serde_json::Value;

/// The request facts a group plan may use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PlanContext {
    /// The calling access key, when the entry authenticated one. `None` is an
    /// admin/local call, which group key binding never bars.
    pub key_id: Option<String>,
    /// The caller's agent label (lower case), from `X-Magpie-Agent` or the
    /// User-Agent product token.
    pub agent: Option<String>,
    /// A conversation id; header first, else a hash of how the conversation
    /// opens. `None` when the request has no text to identify it by.
    pub session: Option<String>,
    /// Estimated tokens across every message.
    pub estimated_tokens: u32,
    /// Whether any message references an image.
    pub has_image: bool,
    /// `none` / `low` / `medium` / `high` / `xhigh` / `max`, as the caller
    /// stated it; `None` when the request does not say.
    pub effort: Option<String>,
    /// True while the conversation is inside one turn — the agent is sending a
    /// tool result back after an assistant call — and false when the last
    /// message is the user's own words. Used by the `turn` affinity mode: a
    /// conversation stays put within a turn, and a new turn routes afresh.
    pub within_turn: bool,
}

/// The conversation headers a client may name its conversation with, in the
/// order they are trusted. `X-Gateway-Session` is this gateway's own; the others
/// are native headers agents already send (magpie, WorkBuddy, Claude Code).
const SESSION_HEADERS: [&str; 4] = [
    "x-gateway-session",
    "x-magpie-session",
    "x-conversation-id",
    "x-claude-code-session-id",
];

/// Header facts captured before the body extractor consumes the request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HeaderHints {
    pub agent: Option<String>,
    pub session: Option<String>,
}

impl HeaderHints {
    pub fn read(headers: &HeaderMap) -> Self {
        let session = SESSION_HEADERS
            .iter()
            .find_map(|name| header_value(headers, name))
            .map(|value| format!("header:{value}"));
        Self {
            agent: agent_of(headers),
            session,
        }
    }
}

fn header_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| {
            !value.is_empty() && value.len() <= 128 && value.chars().all(|ch| !ch.is_control())
        })
        .map(str::to_owned)
}

/// The agent a rule matches: the explicit label first, else the User-Agent's
/// product name (before its first `/` or space), lower case.
fn agent_of(headers: &HeaderMap) -> Option<String> {
    if let Some(label) = header_value(headers, "x-magpie-agent") {
        return Some(label.to_lowercase());
    }
    let user_agent = headers.get("user-agent")?.to_str().ok()?;
    let product = user_agent.split(['/', ' ']).next()?.trim();
    let cleaned: String = product
        .chars()
        .filter(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    Some(cleaned.to_lowercase())
}

/// The facts a plan may use, from the parsed request and the caller's raw body.
pub(crate) fn build(
    key_id: Option<String>,
    hints: HeaderHints,
    request: &CanonicalRequest,
    raw: Option<&Value>,
) -> PlanContext {
    let mut estimated_tokens: u32 = 0;
    let mut has_image = false;
    for message in &request.messages {
        has_image |= message.content.has_image();
        let chars = message.content.joined_text().chars().count();
        // Four characters per token, rounded up, plus a small per-message
        // overhead: an estimate the console labels as one.
        estimated_tokens = estimated_tokens
            .saturating_add(chars.div_ceil(4) as u32)
            .saturating_add(4);
    }
    let session = hints.session.or_else(|| {
        conversation_opening(request).map(|opening| {
            let mut seed = String::with_capacity(opening.len() + 48);
            seed.push_str(key_id.as_deref().unwrap_or(""));
            seed.push('\0');
            seed.push_str(&opening);
            format!("opening:{:016x}", fnv1a(seed.as_bytes()))
        })
    });
    PlanContext {
        key_id,
        agent: hints.agent,
        session,
        estimated_tokens,
        has_image,
        effort: effort_of(raw),
        within_turn: within_turn(request),
    }
}

/// Whether this request is still inside the turn whose user message opened it:
/// the agent is sending tool results back, or continuing from its own call.
///
/// A new turn is the user speaking again: the trailing message is a `user`
/// message that carries their words, not a tool result. An earlier tool call
/// somewhere in the history does not make the request part of that turn — the
/// user's next message closes the previous tool loop.
///
/// * last message is `tool` (a tool result) → still in the turn;
/// * last message is `assistant` with tool calls (the model continuing) →
///   still in the turn;
/// * last message is `user` (the user's own words) → a new turn;
/// * last message `assistant` with text only (a regenerate after a reply) →
///   not a tool loop; treat as a fresh turn so routing can move on.
fn within_turn(request: &CanonicalRequest) -> bool {
    let Some(last) = request.messages.last() else {
        return false;
    };
    match last.role.as_str() {
        "tool" => true,
        "assistant" => last.tool_calls.as_ref().is_some_and(|calls| !calls.is_empty()),
        _ => false,
    }
}

/// The text a conversation is identified by when it sends no session header: the
/// first user message that has text, else the first message with any.
fn conversation_opening(request: &CanonicalRequest) -> Option<String> {
    let first_user = request
        .messages
        .iter()
        .find(|message| message.role == "user")
        .map(|message| message.content.joined_text())
        .filter(|text| !text.trim().is_empty());
    first_user.or_else(|| {
        request
            .messages
            .iter()
            .map(|message| message.content.joined_text())
            .find(|text| !text.trim().is_empty())
    })
}

/// FNV-1a, 64-bit. Only a stable conversation key is needed, not a security
/// primitive; the text itself is never stored.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The reasoning level the caller stated, across the three entry shapes this
/// gateway accepts. `off` is the same as `none`; an unrecognised word is not
/// guessed into a level.
fn effort_of(raw: Option<&Value>) -> Option<String> {
    let raw = raw?;
    let stated = raw
        .get("reasoning_effort")
        .and_then(Value::as_str)
        .or_else(|| {
            raw.get("reasoning")
                .and_then(|reasoning| reasoning.get("effort"))
                .and_then(Value::as_str)
        })
        .or_else(|| {
            raw.get("output_config")
                .and_then(|config| config.get("effort"))
                .and_then(Value::as_str)
        })?;
    match stated.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => Some("none".to_owned()),
        level @ ("low" | "medium" | "high" | "xhigh" | "max") => Some(level.to_owned()),
        _ => None,
    }
}

/// Rank a level for comparisons. `None` is not a level and never satisfies a
/// rule that asks for one.
pub(crate) fn effort_rank(level: &str) -> Option<u8> {
    match level {
        "none" => Some(0),
        "low" => Some(1),
        "medium" => Some(2),
        "high" => Some(3),
        "xhigh" => Some(4),
        "max" => Some(5),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: &str, content: &str) -> gateway_domain::ChatMessage {
        serde_json::from_value(serde_json::json!({"role": role, "content": content})).unwrap()
    }

    fn msg_with_tool_call(role: &str, content: &str) -> gateway_domain::ChatMessage {
        serde_json::from_value(serde_json::json!({
            "role": role, "content": content,
            "tool_calls": [{"id": "call_1", "type": "function",
                "function": {"name": "lookup", "arguments": "{}"}}]
        }))
        .unwrap()
    }

    #[test]
    fn within_turn_is_true_only_for_tool_rounds_and_assistant_continuations() {
        assert!(!within_turn(&CanonicalRequest {
            model: "m".into(),
            messages: vec![msg("user", "hi")],
            ..Default::default()
        }));
        assert!(within_turn(&CanonicalRequest {
            model: "m".into(),
            messages: vec![
                msg("user", "hi"),
                msg_with_tool_call("assistant", ""),
                msg("tool", "result"),
            ],
            ..Default::default()
        }));
        assert!(within_turn(&CanonicalRequest {
            model: "m".into(),
            messages: vec![msg("user", "hi"), msg_with_tool_call("assistant", "")],
            ..Default::default()
        }));
        assert!(!within_turn(&CanonicalRequest {
            model: "m".into(),
            messages: vec![
                msg("user", "hi"),
                msg_with_tool_call("assistant", ""),
                msg("tool", "result"),
                msg("assistant", "done"),
                msg("user", "next"),
            ],
            ..Default::default()
        }));
        assert!(!within_turn(&CanonicalRequest {
            model: "m".into(),
            messages: vec![msg("user", "hi"), msg("assistant", "hi there")],
            ..Default::default()
        }));
    }

    #[test]
    fn build_sets_within_turn_and_keeps_it_false_for_plain_user_turns() {
        let request = CanonicalRequest {
            model: "m".into(),
            messages: vec![
                msg("user", "hi"),
                msg_with_tool_call("assistant", ""),
                msg("tool", "result"),
            ],
            ..Default::default()
        };
        let plan = build(None, HeaderHints::default(), &request, None);
        assert!(plan.within_turn);
        let plain = CanonicalRequest {
            model: "m".into(),
            messages: vec![msg("user", "hi")],
            ..Default::default()
        };
        let plan = build(None, HeaderHints::default(), &plain, None);
        assert!(!plan.within_turn);
    }
}
