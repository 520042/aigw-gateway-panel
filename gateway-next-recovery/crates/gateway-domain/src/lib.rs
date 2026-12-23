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
// Clone is for request-scoped snapshots (the journal keeps the exact row it
// routed against); it does not make the record a DTO or expose it on the wire.
#[derive(Clone)]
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
    /// Prompt tokens the upstream served from its own cache, when it reports
    /// that. `None` is "did not say", never zero.
    #[serde(default)]
    pub cache_read_tokens: Option<u64>,
    /// Prompt tokens the upstream wrote into its cache (Anthropic's
    /// `cache_creation_input_tokens`). OpenAI-compatible upstreams do not report
    /// this, so it stays `None` there.
    #[serde(default)]
    pub cache_write_tokens: Option<u64>,
    /// True when `input_tokens` already counts the cached prompt tokens
    /// (OpenAI-compatible families: `prompt_tokens` includes them); false when it
    /// counts only uncached input (Anthropic's `input_tokens` excludes them).
    /// Without this, a cache hit rate over two families would add apples to
    /// oranges.
    #[serde(default)]
    pub prompt_includes_cache: bool,
    /// Reasoning/thinking tokens the upstream reports apart from the visible
    /// answer (OpenAI's `completion_tokens_details.reasoning_tokens`). They are
    /// already inside `output_tokens`; this says how much of it was thinking.
    /// `None` is "did not say" — Anthropic families fold thinking into
    /// `output_tokens` without a separate figure.
    #[serde(default)]
    pub reasoning_tokens: Option<u64>,
}

/// US$ per million tokens, as the price source states it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelCost {
    pub input: f64,
    #[serde(default)]
    pub output: Option<f64>,
    #[serde(default)]
    pub cache_read: Option<f64>,
    #[serde(default)]
    pub cache_write: Option<f64>,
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
    /// The caller's `X-Magpie-Agent`, when it named one. A label, never a prompt.
    #[serde(default)]
    pub agent: Option<String>,
    /// The caller's `X-Magpie-Purpose` (a cache keep-alive, a probe, …).
    #[serde(default)]
    pub purpose: Option<String>,
    /// What this request cost in US$, from the price known when it finished.
    /// `None` means no price was known, never zero.
    #[serde(default)]
    pub cost_usd: Option<f64>,
    pub created_at: u64,
}

/// One outbound attempt that belongs to a client request.
///
/// A request may try several accounts or fallback targets; each is a separate
/// row so "why did this take three attempts" is answerable from the console. The
/// fields are the same allowlisted metadata as [`RequestRecord`]: no messages,
/// response text, URLs, credentials or account emails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestAttempt {
    pub request_id: String,
    /// 0-based order within the request. Position 0 is the first attempt.
    pub position: u32,
    pub source_id: String,
    pub account_id: Option<String>,
    /// Model actually sent upstream on this attempt.
    pub model: String,
    /// `success` or `error`.
    pub status: String,
    pub status_code: u16,
    pub error_code: Option<String>,
    pub duration_ms: u64,
    pub created_at: u64,
}

/// One account in a source's ordered pool, with its current usability.
///
/// This is a control-plane view: no credential bytes, no email. `position` is the
/// operator's attempt order; `cooldown_*` says why the router is currently
/// skipping it (if it is).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAccountView {
    pub account_id: String,
    pub name: String,
    pub platform: String,
    pub status: String,
    pub expires_at: Option<u64>,
    pub cooldown_until: Option<u64>,
    pub cooldown_reason: Option<String>,
    /// Models this account listed in its last successful all-account sync;
    /// `None` means no account-level catalogue has been collected yet.
    pub model_count: Option<u64>,
}

/// A candidate the router skipped before choosing an outbound account.
///
/// Separate from [`RequestAttempt`] on purpose: a skipped account produced no
/// upstream response, and counting it as an attempt would make "two attempts"
/// mean two calls when only one happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestSkip {
    pub request_id: String,
    pub position: u32,
    pub source_id: String,
    pub account_id: String,
    /// Stable reason, e.g. `account_cooling`.
    pub reason: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MessageContent {
    #[default]
    Absent,
    Null,
    Text(String),
    /// A multi-part turn: text and referenced images, in the caller's order.
    ///
    /// The gateway transmits these; it never decodes, stores or writes an image.
    /// Only the two kinds the three entry protocols share are represented, so a
    /// part this build does not understand is a parse error rather than
    /// something silently dropped.
    Parts(Vec<ContentPart>),
}

/// One piece of a multi-part message content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentPart {
    Text(String),
    Image {
        /// `https://…`, `http://…` or an inline `data:image/…;base64,…` URL.
        /// A remote URL is passed through, never fetched by the gateway.
        url: String,
        /// OpenAI's `detail` hint (`auto`/`low`/`high`); absent means the
        /// platform's own default.
        detail: Option<String>,
    },
}

impl ContentPart {
    /// Split an inline media URL into `(media_type, base64_payload)`.
    ///
    /// Shared by validation and the Anthropic adapter so the two cannot disagree
    /// about what counts as an inline image.
    pub fn split_data_url(url: &str) -> Option<(&str, &str)> {
        let rest = url.strip_prefix("data:")?;
        let (meta, data) = rest.split_once(',')?;
        let media = meta.strip_suffix(";base64")?;
        if media.is_empty() || data.is_empty() {
            return None;
        }
        Some((media, data))
    }

    /// Whether this URL is a well-formed inline base64 image.
    pub fn is_data_image(url: &str) -> bool {
        let Some((media, data)) = Self::split_data_url(url) else {
            return false;
        };
        media.starts_with("image/")
            && data
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    }
}

/// The parts a canonical message carried, in the caller's order.
///
/// Used by validation and by adapters that rebuild a platform's own shape.
#[derive(Serialize)]
struct RawPartRef<'a> {
    r#type: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image_url: Option<serde_json::Value>,
}

impl Serialize for ContentPart {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Text(text) => RawPartRef {
                r#type: "text",
                text: Some(text),
                image_url: None,
            }
            .serialize(serializer),
            Self::Image { url, detail } => {
                let mut image = serde_json::Map::new();
                image.insert("url".into(), serde_json::Value::String(url.clone()));
                if let Some(detail) = detail {
                    image.insert("detail".into(), serde_json::Value::String(detail.clone()));
                }
                RawPartRef {
                    r#type: "image_url",
                    text: None,
                    image_url: Some(serde_json::Value::Object(image)),
                }
                .serialize(serializer)
            }
        }
    }
}

/// The wire shape accepted for one part.
///
/// `deny_unknown_fields` on every level is deliberate: an extra field in a block
/// means this build does not understand the caller's intent, and forwarding it
/// after dropping the unknown part would change what was asked for.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawContent {
    Text(String),
    Parts(Vec<RawPart>),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum RawPart {
    Text { text: String },
    ImageUrl { image_url: RawImageUrl },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawImageUrl {
    url: String,
    #[serde(default)]
    detail: Option<String>,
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
    /// Whether this turn references at least one image.
    pub fn has_image(&self) -> bool {
        matches!(self, Self::Parts(parts) if parts.iter().any(|part| matches!(part, ContentPart::Image { .. })))
    }
    /// The image parts, in order.
    pub fn images(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        let parts: &[ContentPart] = match self {
            Self::Parts(parts) => parts,
            _ => &[],
        };
        parts.iter().filter_map(|part| match part {
            ContentPart::Image { url, detail } => Some((url.as_str(), detail.as_deref())),
            ContentPart::Text(_) => None,
        })
    }
    /// All text in the turn, joined in order. A plain text turn is itself.
    pub fn joined_text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Parts(parts) => {
                let mut out = String::new();
                for part in parts {
                    if let ContentPart::Text(text) = part {
                        out.push_str(text);
                    }
                }
                out
            }
            Self::Absent | Self::Null => String::new(),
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
            // A part list is sent as an array, which is what every entry
            // protocol writes when a turn carries more than text.
            Self::Parts(parts) => serializer.serialize_some(parts),
            Self::Absent | Self::Null => serializer.serialize_none(),
        }
    }
}
impl<'de> Deserialize<'de> for MessageContent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(
            Option::<RawContent>::deserialize(deserializer)?.map_or(Self::Null, |raw| match raw {
                RawContent::Text(text) => Self::Text(text),
                RawContent::Parts(parts) => Self::Parts(
                    parts
                        .into_iter()
                        .map(|part| match part {
                            RawPart::Text { text } => ContentPart::Text(text),
                            RawPart::ImageUrl { image_url } => ContentPart::Image {
                                url: image_url.url,
                                detail: image_url.detail,
                            },
                        })
                        .collect(),
                ),
            }),
        )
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

/// One configured Provider connection: the unit that owns an implementation,
/// a site, an optional account reference and the approved capability set.
///
/// The implementation identity is explicit and version-pinned. A package
/// connection names the exact installed package version, its content digest and
/// the execution fingerprint the host was built against; a first-party
/// connection names the implementation id. Routing must treat
/// `(connection_id, upstream_model)` as the target, never a provider name alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConnection {
    pub id: String,
    pub provider_id: String,
    pub display_name: String,
    /// Site/variant within one Provider (e.g. `qoder.com` vs `qoder.cn`).
    pub site: Option<String>,
    /// `first_party` or `package`.
    pub implementation_kind: String,
    pub implementation_id: Option<String>,
    pub package_name: Option<String>,
    pub package_version: Option<String>,
    pub package_sha256: Option<String>,
    pub execution_fingerprint: Option<String>,
    pub base_url: Option<String>,
    /// Explicit opt-in for a loopback/private base URL; never inferred.
    pub allow_private: bool,
    /// Metadata only: none / api_key / oauth / device / cookie / static_token.
    pub auth_kind: String,
    /// Opaque Vault account reference. Never credential bytes.
    pub credential_ref: Option<String>,
    /// Capabilities explicitly approved by the operator. Empty means none.
    pub capabilities: Vec<String>,
    pub enabled: bool,
    /// unconfigured / ready / disabled. Routing errors are set by later stages.
    pub status: String,
    pub last_error: Option<String>,
    pub revision: i64,
    pub created_at: u64,
    pub updated_at: u64,
    /// Whether the daily automatic check-in may run for this connection. Manual
    /// `POST /checkin` is still allowed when false; the switch only controls the
    /// background loop.
    pub checkin_enabled: bool,
}

/// One model row owned by a connection. The connection id is the routing
/// scope: the same upstream model id on two sites is two distinct targets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderConnectionModel {
    pub model: String,
    pub display_name: Option<String>,
    pub owned_by: Option<String>,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub modalities: Vec<String>,
    pub reasoning: bool,
    pub free: bool,
    /// The vendor's credit multiplier (magpie rate); 0 = none given.
    #[serde(default)]
    pub rate: f64,
    /// The catalogue's own price: US$ per million tokens. `input` is the only
    /// required bucket; the others stay `None` when the source did not price
    /// them. `None` here means "not declared", never "free".
    #[serde(default)]
    pub cost: Option<ModelCost>,
    /// available / deprecated.
    pub status: String,
    pub fetched_at: Option<u64>,
    pub first_seen_at: u64,
    pub last_seen_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CanonicalEvent {
    TextDelta { text: String },
    Usage { usage: Usage },
    Error { code: String },
    Done,
}


/// A member's speed preference (magpie's `Group.Fast` / `Group.Ultra`): the
/// group sends it in its vendor's fast mode. `standard` is the default and
/// sends nothing, exactly as before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceTier {
    Standard,
    /// `service_tier: "priority"` on Chat and Responses.
    Fast,
    /// `service_tier: "ultrafast"` where the vendor has it; falls back to
    /// `priority` where it does not.
    Ultrafast,
}

impl ServiceTier {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "standard" | "" => Some(Self::Standard),
            "fast" | "priority" => Some(Self::Fast),
            "ultrafast" => Some(Self::Ultrafast),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Fast => "fast",
            Self::Ultrafast => "ultrafast",
        }
    }

    /// The `service_tier` body field an upstream receives. `None` for
    /// Standard: the field is left out, not sent as `default`.
    pub fn wire_tier(self) -> Option<&'static str> {
        match self {
            Self::Standard => None,
            // OpenAI spells its fast mode `priority` (Codex's `fast` is read
            // as priority, magpie codex_tier.go).
            Self::Fast => Some("priority"),
            Self::Ultrafast => Some("ultrafast"),
        }
    }
}

#[cfg(test)]
mod service_tier_tests {
    use super::*;

    #[test]
    fn parse_and_wire_words_match_magpie() {
        assert_eq!(ServiceTier::parse("standard"), Some(ServiceTier::Standard));
        assert_eq!(ServiceTier::parse(""), Some(ServiceTier::Standard));
        assert_eq!(ServiceTier::parse("fast"), Some(ServiceTier::Fast));
        assert_eq!(ServiceTier::parse("priority"), Some(ServiceTier::Fast));
        assert_eq!(ServiceTier::parse("ULTRAFAST"), Some(ServiceTier::Ultrafast));
        assert_eq!(ServiceTier::parse("turbo"), None);
        assert_eq!(ServiceTier::Standard.wire_tier(), None);
        assert_eq!(ServiceTier::Fast.wire_tier(), Some("priority"));
        assert_eq!(ServiceTier::Ultrafast.wire_tier(), Some("ultrafast"));
    }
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
            json!({"role":"assistant","tool_calls":null}),
            json!({"role":"tool","content":"ok","tool_call_id":null}),
            json!({"role":"user","content":"hi","extra":true}),
        ] {
            assert!(serde_json::from_value::<ChatMessage>(message).is_err());
        }
        // A part this build does not understand is an error, not something to
        // drop: forwarding the rest would change what the caller asked for.
        for content in [
            json!([{"type":"audio","audio":{"data":"AAAA"}}]),
            json!([{"type":"text","text":"hi","extra":1}]),
            json!([{"type":"image_url","image_url":{"url":"https://x/y.png","detail":"low","extra":1}}]),
        ] {
            assert!(serde_json::from_value::<ChatMessage>(
                json!({"role":"user","content":content})
            )
            .is_err());
        }
    }

    #[test]
    fn multipart_content_round_trips_and_keeps_part_order() {
        let message = json!({"role":"user","content":[
            {"type":"text","text":"what is this?"},
            {"type":"image_url","image_url":{"url":"data:image/png;base64,AAAA","detail":"low"}},
            {"type":"text","text":"answer briefly"}
        ]});
        let parsed: ChatMessage = serde_json::from_value(message.clone()).unwrap();
        assert!(parsed.content.has_image());
        assert_eq!(parsed.content.joined_text(), "what is this?answer briefly");
        assert_eq!(
            parsed.content.images().collect::<Vec<_>>(),
            vec![("data:image/png;base64,AAAA", Some("low"))]
        );
        // Byte-for-byte: a passthrough must not reorder or reshape the parts.
        assert_eq!(serde_json::to_value(&parsed).unwrap(), message);
        assert!(ContentPart::is_data_image("data:image/png;base64,AAAA"));
        assert!(!ContentPart::is_data_image("data:image/png,AAAA"));
        assert!(!ContentPart::is_data_image("data:text/plain;base64,AAAA"));

    }
}
