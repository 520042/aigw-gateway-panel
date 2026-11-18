pub mod subscription;
pub mod verification;
pub use subscription::*;
pub use verification::*;

use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn new_id(prefix: &str) -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    format!(
        "{prefix}{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    None,
    Bearer,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub auth_kind: AuthKind,
    /// Adapter that handles this source. Defaults to the built-in
    /// `openai-compatible` plugin; the core never branches on it.
    pub plugin_id: String,
    /// Catalogue entry this source was created from, when it came from one.
    ///
    /// Optional because a hand-typed endpoint is a legitimate source: "no
    /// provider" means "not a known platform", not "incomplete". Never
    /// back-filled by matching on `base_url`, which would attribute a source to a
    /// platform its operator never chose.
    pub provider_id: Option<String>,
    pub enabled: bool,
    pub allow_private: bool,
    pub is_demo: bool,
    pub models: Vec<String>,
    pub has_secret: bool,
    pub status: String,
    pub last_error: Option<String>,
    pub updated_at: u64,
}

// Never serialize the storage record: only Source is a control-plane DTO.
pub struct SourceRecord {
    pub source: Source,
    pub encrypted_secret: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessKey {
    pub id: String,
    pub label: String,
    pub prefix: String,
    pub enabled: bool,
    pub created_at: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestRecord {
    pub id: String,
    pub source_id: String,
    pub model: String,
    /// Which client key issued the request; `None` for admin-console calls.
    /// This is an opaque key id, never the token.
    pub key_id: Option<String>,
    pub status: String,
    pub status_code: u16,
    pub error_code: Option<String>,
    pub stream: bool,
    pub ttfb_ms: Option<u64>,
    pub duration_ms: u64,
    pub usage: Usage,
    pub created_at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MessageContent {
    #[default]
    Absent,
    Null,
    Text(String),
}

impl MessageContent {
    pub fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }
}
impl From<&str> for MessageContent {
    fn from(text: &str) -> Self {
        Self::Text(text.into())
    }
}
impl From<String> for MessageContent {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}
impl Serialize for MessageContent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Text(text) => serializer.serialize_str(text),
            Self::Absent | Self::Null => serializer.serialize_none(),
        }
    }
}
impl<'de> Deserialize<'de> for MessageContent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Option::<String>::deserialize(deserializer)?.map_or(Self::Null, Self::Text))
    }
}

// Optional transport fields may be omitted, but explicit null is not a valid
// definition/choice/call. Do not silently turn null into an omitted field.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatMessage {
    pub role: String,
    #[serde(default, skip_serializing_if = "MessageContent::is_absent")]
    pub content: MessageContent,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolType {
    Function,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolDefinition {
    pub r#type: ToolType,
    pub function: FunctionDefinition,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunctionDefinition {
    pub name: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    // Schema keywords are provider data, not transport fields. Keep them all.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub parameters: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub strict: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolCall {
    pub id: String,
    pub r#type: ToolType,
    pub function: FunctionCall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunctionCall {
    pub name: String,
    // Opaque JSON-encoded arguments: transport never executes or rewrites them.
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChoiceMode {
    None,
    Auto,
    Required,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunctionName {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedToolChoice {
    pub r#type: ToolType,
    pub function: FunctionName,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ToolChoice {
    Mode(ToolChoiceMode),
    Named(NamedToolChoice),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanonicalRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub stream: bool,
    // Absent optionals must also be absent in the serialized form: the wire
    // body never sends null for a slot the caller did not provide. The
    // `present` deserializer keeps rejecting explicit nulls on input.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_tokens: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub temperature: Option<f32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub tools: Option<Vec<ToolDefinition>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub tool_choice: Option<ToolChoice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CanonicalEvent {
    TextDelta { text: String },
    Usage { usage: Usage },
    Error { code: String },
    Done,
}

#[cfg(test)]
mod tool_transport_tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn content_preserves_absent_null_text_and_schema_keywords() {
        for content in [None, Some(Value::Null), Some(json!("checking"))] {
            let mut message = json!({"role":"assistant","tool_calls":[{"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{ \"city\": \"北京\" }"}}]});
            if let Some(content) = content {
                message["content"] = content;
            }
            let parsed: ChatMessage = serde_json::from_value(message.clone()).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), message);
        }
        let tool = json!({"type":"function","function":{"name":"lookup","description":"city lookup","strict":true,"parameters":{"type":"object","properties":{"city":{"type":"string","provider_keyword":17}},"additionalProperties":false}}});
        let parsed: ToolDefinition = serde_json::from_value(tool.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), tool);
    }

    #[test]
    fn unknown_transport_fields_wrong_types_and_null_are_rejected_at_every_level() {
        for tool in [
            json!({"type":"function","function":{"name":"f"},"extra":true}),
            json!({"type":"function","function":{"name":"f","extra":true}}),
            json!({"type":"custom","function":{"name":"f"}}),
            json!({"type":"function","function":{"name":"f","parameters":[]}}),
            json!({"type":"function","function":{"name":"f","strict":null}}),
        ] {
            assert!(serde_json::from_value::<ToolDefinition>(tool).is_err());
        }
        for call in [
            json!({"id":"c","type":"function","function":{"name":"f","arguments":"{}"},"extra":0}),
            json!({"id":"c","type":"function","function":{"name":"f","arguments":"{}","extra":0}}),
            json!({"id":"c","type":"function","function":{"name":"f","arguments":{}}}),
        ] {
            assert!(serde_json::from_value::<ToolCall>(call).is_err());
        }
        for choice in [
            json!("any"),
            json!(null),
            json!({"type":"function","function":{"name":"f","extra":0}}),
            json!({"type":"function","function":{"name":"f"},"extra":0}),
        ] {
            assert!(serde_json::from_value::<ToolChoice>(choice).is_err());
        }
        for (field, value) in [
            ("tools", Value::Null),
            ("tool_choice", Value::Null),
            ("functions", json!([])),
            ("function_call", json!("auto")),
            ("parallel_tool_calls", json!(false)),
            ("response_format", json!({"type":"json_object"})),
            ("unknown", json!(1)),
        ] {
            let mut request = json!({"model":"m","messages":[{"role":"user","content":"hi"}]});
            request[field] = value;
            assert!(
                serde_json::from_value::<CanonicalRequest>(request).is_err(),
                "{field}"
            );
        }
        for message in [
            json!({"role":"user","content":[{"type":"text","text":"hi"}]}),
            json!({"role":"assistant","tool_calls":null}),
            json!({"role":"tool","content":"ok","tool_call_id":null}),
            json!({"role":"user","content":"hi","extra":true}),
        ] {
            assert!(serde_json::from_value::<ChatMessage>(message).is_err());
        }
    }
}
