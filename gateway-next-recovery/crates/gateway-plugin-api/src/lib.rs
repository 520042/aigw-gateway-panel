//! Versioned, transport-only contract for gateway plugins.
//!
//! This crate deliberately contains no adapter runtime, networking, or storage code.

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};
use thiserror::Error;

/// Version of the plugin contract understood by this gateway.
pub const API_VERSION: u32 = 1;

const MAX_ID_LEN: usize = 64;
const MAX_TEXT_LEN: usize = 4096;
/// A field default is a URL or a short literal, never a payload.
const MAX_FIELD_DEFAULT_LEN: usize = 2048;

/// A stable plugin identifier (for example, `openai-compatible`).
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PluginId(String);

impl PluginId {
    pub fn new(value: impl Into<String>) -> Result<Self, PluginError> {
        let value = value.into();
        validate_identifier("plugin id", &value, MAX_ID_LEN)?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PluginId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl AsRef<str> for PluginId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl TryFrom<String> for PluginId {
    type Error = PluginError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<&str> for PluginId {
    type Error = PluginError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl Serialize for PluginId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PluginId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(de::Error::custom)
    }
}

/// Human-readable text with an optional BCP-47 locale map.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalizedText {
    pub default: String,
    #[serde(default)]
    pub translations: BTreeMap<String, String>,
}

impl LocalizedText {
    pub fn new(default: impl Into<String>) -> Self {
        Self {
            default: default.into(),
            translations: BTreeMap::new(),
        }
    }

    fn validate(&self, field: &'static str) -> Result<(), PluginError> {
        validate_text(field, &self.default)?;
        for (locale, text) in &self.translations {
            if locale.trim().is_empty() || locale.len() > 32 {
                return Err(PluginError::InvalidField {
                    field: field.into(),
                    reason: "invalid locale".into(),
                });
            }
            validate_text(field, text)?;
        }
        Ok(())
    }
}

/// Transport-level capabilities advertised by a plugin.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginCapabilities {
    #[serde(default)]
    pub chat: bool,
    #[serde(default)]
    pub embeddings: bool,
    #[serde(default)]
    pub streaming: bool,
    /// The upstream refuses non-streaming chat outright. Some agent-client
    /// relays answer 400 "Non-stream chat request is currently not supported",
    /// so this is a real, declarable platform difference: with it set, the host
    /// sends `stream:true` for verification and aggregates when a caller asked
    /// for a single response.
    #[serde(default)]
    pub streaming_only: bool,
    /// This platform has nothing to enumerate, so the catalogue is the fixed list
    /// in the provider manifest.
    ///
    /// Reserved for a **platform fact**, and the bar for calling something a fact
    /// is a recorded exclusion, not a failed attempt. Two legitimate cases:
    ///
    /// - The upstream has no chat endpoint at all (WPS: `chat_supported = false`).
    /// - The model names are this adapter's own mode switches rather than entries
    ///   in an upstream catalogue (Doubao's `CHAT_MODELS` dict, DeepSeek Web's
    ///   `resolveDeepSeekChatOptions`, SCNet's constant `SCNet-Max`).
    ///
    /// What it must **not** be used for: "this build has not found the endpoint".
    /// Setting it for WorkBuddy, Qoder and Xiaohuanxiong was wrong — all three do
    /// serve a catalogue, at paths this repo had not learned (`/v3/config`,
    /// `algo/api/v2/model/list`, `api/web/llm/v2/model_catalog`). See
    /// `Provider::models_path` for how such a platform is described instead.
    ///
    /// Reference implementations put the same distinction in their own words;
    /// Agent2API's `adapter.rs` records that two providers were wrongly declared
    /// "no catalogue" twice and that a claim of absence must be able to explain how
    /// the endpoint was excluded.
    #[serde(default)]
    pub static_models: bool,
    #[serde(default)]
    pub tool_calling: bool,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub reranking: bool,
    /// Must remain false: plugin diagnostics are not allowed to contain secrets.
    #[serde(default)]
    pub logs_sensitive_data: bool,
}

impl PluginCapabilities {
    fn validate(&self) -> Result<(), PluginError> {
        if self.streaming && !self.chat {
            return Err(PluginError::CapabilityConflict(
                "streaming requires chat".into(),
            ));
        }
        // Streaming-only is a claim about the upstream, so it is meaningless
        // (and misleading) without both chat and streaming support.
        if self.streaming_only && !(self.chat && self.streaming) {
            return Err(PluginError::CapabilityConflict(
                "streaming_only requires chat and streaming".into(),
            ));
        }
        if self.tool_calling && !self.chat {
            return Err(PluginError::CapabilityConflict(
                "tool_calling requires chat".into(),
            ));
        }
        // A capability is a promise that the host has a consumer for it. These
        // three have no endpoint, no validation path and no UI: declaring one
        // would put a capability in the catalogue that the gateway cannot honour.
        // They are refused at load until the consumer exists, rather than being
        // displayed as available.
        for (name, declared) in [
            ("embeddings", self.embeddings),
            ("reranking", self.reranking),
            ("vision", self.vision),
        ] {
            if declared {
                return Err(PluginError::CapabilityConflict(format!(
                    "{name} has no host consumer yet"
                )));
            }
        }
        if self.logs_sensitive_data {
            return Err(PluginError::SensitiveLoggingForbidden);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AdapterKind {
    /// `rename_all` alone would derive `open_ai_compatible`; a hand-written
    /// manifest should type the name it actually says out loud.
    #[serde(rename = "openai_compatible")]
    OpenAiCompatible,
    /// A platform whose protocol is not OpenAI-compatible, handled by an adapter
    /// compiled into this binary.
    ///
    /// The manifest still declares the fields, capabilities and model policy; the
    /// adapter id selects which built-in implementation does the translation. An
    /// id with no implementation is reported as unavailable rather than silently
    /// falling back to passthrough — a source that quietly sent OpenAI-shaped JSON
    /// to a platform expecting something else would fail with an unhelpful error
    /// from the upstream.
    Builtin,
    Trusted,
    /// Reserved for a future out-of-process adapter.
    Sidecar,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FieldKind {
    Text,
    Url,
    Secret,
    Number,
    Boolean,
    Select { options: Vec<String> },
}

/// The bounded host setting represented by a manifest field.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldBinding {
    BaseUrl,
    Secret,
    AllowPrivate,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldSchema {
    pub id: String,
    #[serde(default)]
    pub binding: Option<FieldBinding>,
    pub label: LocalizedText,
    pub kind: FieldKind,
    #[serde(default)]
    pub required: bool,
    /// Whether the value is secret and must never be logged or returned in a sanitized config.
    #[serde(default)]
    pub sensitive: bool,
    #[serde(default)]
    pub description: Option<LocalizedText>,
    /// A non-secret value the manifest already knows, offered as the field's
    /// starting value so the operator does not have to look it up.
    ///
    /// This exists because a built-in adapter's vendor origin is a fact the
    /// manifest author already knows: nineteen manifests named their host only
    /// in prose, so adding one of those sources meant copying a URL out of a
    /// hint by hand. A default is a starting value, not a constraint — the
    /// operator can still change it and the host validates whatever is saved.
    #[serde(default)]
    pub default: Option<String>,
}

impl FieldSchema {
    pub fn effective_binding(&self) -> Option<FieldBinding> {
        self.binding.or(match self.id.as_str() {
            "base_url" => Some(FieldBinding::BaseUrl),
            "api_key" => Some(FieldBinding::Secret),
            "allow_private" => Some(FieldBinding::AllowPrivate),
            _ => None,
        })
    }

    /// The value a new source starts with, or `None`.
    ///
    /// Nothing is returned for a sensitive field whatever the manifest says:
    /// the one place a default would be most convenient (a credential) is the
    /// one place it must never be honoured. A default that shipped in a manifest
    /// would be a working credential inside the binary and in source control.
    pub fn initial_value(&self) -> Option<&str> {
        if self.sensitive {
            return None;
        }
        self.default
            .as_deref()
            .filter(|value| !value.trim().is_empty())
    }

    fn validate(&self, location: &str) -> Result<(), PluginError> {
        validate_identifier("field id", &self.id, MAX_ID_LEN).map_err(|_| {
            PluginError::InvalidField {
                field: location.into(),
                reason: "invalid field id".into(),
            }
        })?;
        self.label.validate("field label")?;
        if let Some(description) = &self.description {
            description.validate("field description")?;
        }
        if let FieldKind::Select { options } = &self.kind {
            if options.is_empty() || options.iter().any(|option| option.trim().is_empty()) {
                return Err(PluginError::InvalidField {
                    field: self.id.clone(),
                    reason: "select options must not be empty".into(),
                });
            }
        }
        if (looks_sensitive(&self.id) || self.kind == FieldKind::Secret) && !self.sensitive {
            return Err(PluginError::SensitiveFieldNotMarked {
                field: self.id.clone(),
            });
        }
        // A default is shipped inside the binary, so it may never look like a
        // credential. `initial_value` also refuses sensitive fields; rejecting
        // it here turns a manifest author's mistake into a load failure instead
        // of a silently ignored line.
        if let Some(default) = &self.default {
            if self.sensitive || self.kind == FieldKind::Secret || looks_sensitive(&self.id) {
                return Err(PluginError::InvalidField {
                    field: self.id.clone(),
                    reason: "a secret field cannot carry a default".into(),
                });
            }
            if default.trim().is_empty() || default.len() > MAX_FIELD_DEFAULT_LEN {
                return Err(PluginError::InvalidField {
                    field: self.id.clone(),
                    reason: "invalid field default".into(),
                });
            }
            if default.chars().any(char::is_control) {
                return Err(PluginError::InvalidField {
                    field: self.id.clone(),
                    reason: "field default contains control characters".into(),
                });
            }
            // A base URL default is a destination, so it gets the same syntax
            // rule the host applies to a saved source: an unusable default would
            // fail at save time with a message that points at the operator
            // rather than at the manifest.
            if self.effective_binding() == Some(FieldBinding::BaseUrl) && !is_http_url(default) {
                return Err(PluginError::InvalidField {
                    field: self.id.clone(),
                    reason: "base URL default must be an http(s) URL".into(),
                });
            }
            // A select default that is not one of its own options can never be
            // chosen, so it would render as an invalid selection.
            if let FieldKind::Select { options } = &self.kind {
                if !options.iter().any(|option| option == default) {
                    return Err(PluginError::InvalidField {
                        field: self.id.clone(),
                        reason: "select default must be one of its options".into(),
                    });
                }
            }
        }
        Ok(())
    }
}

/// Syntax-only check: a scheme, a host and no whitespace. Reachability is not a
/// manifest property, and the guarded resolver decides that at call time.
fn is_http_url(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed != value || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.starts_with('@') && !host.contains('@')
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthSchema {
    #[serde(default)]
    pub fields: Vec<FieldSchema>,
}

impl AuthSchema {
    fn validate(&self) -> Result<(), PluginError> {
        validate_fields(&self.fields, "auth")
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSchema {
    #[serde(default)]
    pub fields: Vec<FieldSchema>,
}

impl SourceSchema {
    fn validate(&self) -> Result<(), PluginError> {
        validate_fields(&self.fields, "source")
    }
}

/// Where a plugin's credential travels on the wire.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthPlacement {
    /// `Authorization: Bearer <secret>`.
    #[default]
    Bearer,
    /// A vendor header, named by `auth_header`.
    ///
    /// The value is validated as visible ASCII only, because a token has no
    /// business containing spaces or control bytes.
    Header,
    /// A `Cookie` header carrying the session transcript pasted by the operator.
    ///
    /// This is a distinct placement rather than "header named Cookie" because a
    /// cookie string legitimately contains spaces and semicolons, which the
    /// `Header` validation refuses on purpose. Keeping the relaxed rule on its
    /// own variant means widening it cannot accidentally loosen a token header.
    ///
    /// Use only for platforms that authenticate with a browser session the
    /// operator obtained by logging into their own account; the gateway never
    /// creates such a session itself.
    Cookie,
    /// HTTP Basic: `Authorization: Basic base64(key:secret)`.
    ///
    /// A distinct placement because the credential is a *pair*, not one value,
    /// and Basic auth is a defined scheme rather than a vendor header: encoding
    /// it as `header` with name `Authorization` would let a manifest produce a
    /// malformed value the upstream rejects as 401.
    Basic,
    /// No credential is sent at all.
    None,
}

/// Paths and credential placement an adapter uses against its upstream.
///
/// A profile may change **how** a request is addressed and authenticated; it may
/// never change **where** it goes. The relay still derives scheme, host and port
/// from the source's own `base_url`, so a manifest cannot redirect a stored
/// credential to a host the user did not configure.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProtocolProfile {
    /// Path appended to the source base URL for a chat completion.
    pub chat_path: String,
    /// Path appended to the source base URL for the model list.
    pub models_path: String,
    /// Where the ids sit in the model-list reply.
    ///
    /// The default reads `data[].id`, the OpenAI shape, which covers most
    /// endpoints but is not universal: WorkBuddy answers `data.models[]` at
    /// `/v3/config`, and Xiaohuanxiong nests its catalogue under
    /// `data.categories[].models[]`. Declaring the shape is what lets a
    /// manifest-only platform sync; declaring a shape the reply does not match
    /// yields an explicit "no models" error rather than a silent empty list.
    #[serde(default)]
    pub models_shape: ModelCatalogShape,
    /// This catalogue names models by display name or alias instead of `id`.
    ///
    /// Set when a platform's own catalogue is known to work that way. Without it,
    /// an entry with no `id` fails the sync; with it, the entry is skipped and the
    /// rest of the catalogue is still stored. Defaults to false so a genuinely
    /// malformed reply keeps being reported rather than silently shrinking the list.
    #[serde(default)]
    pub models_tolerant: bool,
    #[serde(default)]
    pub auth_placement: AuthPlacement,
    /// Header name used when `auth_placement = "header"`.
    #[serde(default)]
    pub auth_header: Option<String>,
    /// Header name carrying a vendor-specific API version, if any.
    #[serde(default)]
    pub api_version_header: Option<String>,
    /// Static value for `api_version_header`.
    #[serde(default)]
    pub api_version: Option<String>,
    /// Rename request body fields. This is independent of response decoding.
    #[serde(default)]
    pub request_fields: RequestFieldMap,
    /// Project a non-streaming upstream JSON object onto known completion slots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_fields: Option<ResponseFieldMap>,
    /// Fixed headers the upstream requires on every request.
    ///
    /// Some platforms gate on client metadata rather than a credential: a
    /// version string, a client name, a tracing header. They are not secrets and
    /// do not vary per request, so they belong in the manifest rather than in the
    /// credential. Header names are validated and a few privileged ones are
    /// refused — a manifest must not be able to override the credential or the
    /// framing headers the gateway owns.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fixed_headers: std::collections::BTreeMap<String, String>,
    /// Which built-in adapter implements this platform's protocol, when
    /// `adapter_kind = "builtin"`. The manifest still declares the paths, auth and
    /// capabilities; the adapter owns the request body and the stream shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builtin_id: Option<String>,
    /// How the request is signed, for upstreams that want a computed signature
    /// instead of (or in addition to) a bearer token.
    ///
    /// Kept as raw JSON here and interpreted by the relay, so the plugin contract
    /// does not depend on the transport crate. It is validated when the manifest
    /// is loaded: a scheme that cannot be computed correctly must fail there, not
    /// surface as a 401 that looks like an expired credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing: Option<serde_json::Value>,
    /// Whether this platform's remote agent may be told to proceed
    /// automatically, without the caller deciding.
    ///
    /// **A manifest cannot set this to true.** It remains in the schema so older
    /// manifests parse, but `true` is a load-time refusal (`validate`), and the
    /// host passes a hardcoded `false` downstream. Answering a platform's
    /// "approve this tool call?" on the caller's behalf is the gateway executing
    /// remote agent work, not relaying it; that decision is not a plugin's to
    /// make. A future host-level switch, if one is ever added, belongs in server
    /// configuration with its own audit point.
    #[serde(default)]
    pub auto_approve_remote_actions: bool,
}

/// Where the model ids sit in a catalogue reply.
///
/// Named after the shape rather than the platform, because the shape is the
/// portable fact: two platforms can share one and one platform can change its
/// path without changing how ids are nested. Declaring it in the manifest keeps
/// a manifest-only platform syncable without a compiled adapter for every
/// catalogue format.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelCatalogShape {
    /// `data[].id` — the OpenAI shape.
    #[default]
    OpenAiData,
    /// `data.models[].id`, filtered to chat-capable entries (WorkBuddy `/v3/config`).
    ModelsArray,
    /// `data[].id` where `data` is itself the array (WorkBuddy enterprise call).
    DataArray,
    /// `data.categories[].models[].name` — the id is `name` (Xiaohuanxiong).
    Categories,
    /// `chat[]` entries with `key` + `display_name`; the id is the display name
    /// with whitespace removed, which is the name the official client sends.
    ChatDisplayName,
}

/// How canonical request fields are named in the upstream body.
///
/// Deliberately a fixed set of known slots rather than a general transformation
/// language: a manifest can rename and relocate fields the gateway already
/// understands, and nothing else. `None` keeps the canonical OpenAI names, so a
/// manifest that omits the section behaves exactly as before.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestFieldMap {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub messages: Option<String>,
    #[serde(default)]
    pub stream: Option<String>,
    #[serde(default)]
    pub max_tokens: Option<String>,
    #[serde(default)]
    pub temperature: Option<String>,
    #[serde(default)]
    pub tools: Option<String>,
    #[serde(default)]
    pub tool_choice: Option<String>,
    /// Fields copied verbatim into the upstream body on every request.
    #[serde(default)]
    pub fixed: BTreeMap<String, String>,
}

/// Fixed destination slots for a text completion. Paths are bounded JSON
/// pointers: `choices` and counters start at the root; content and finish
/// reason start at each choice object. No expressions or arbitrary writes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponseFieldMap {
    pub choices: String,
    pub content: String,
    pub finish_reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<String>,
}

impl ResponseFieldMap {
    fn validate(&self) -> Result<(), PluginError> {
        for (name, path) in [
            ("choices", Some(self.choices.as_str())),
            ("content", Some(self.content.as_str())),
            ("finish_reason", Some(self.finish_reason.as_str())),
            ("prompt_tokens", self.prompt_tokens.as_deref()),
            ("completion_tokens", self.completion_tokens.as_deref()),
            ("total_tokens", self.total_tokens.as_deref()),
        ] {
            let Some(path) = path else { continue };
            if path.len() > 256
                || path.strip_prefix('/').is_none_or(|parts| {
                    parts.split('/').count() > 8
                        || parts.split('/').any(|part| {
                            part.is_empty()
                                || !part
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                        })
                })
            {
                return Err(PluginError::InvalidField {
                    field: format!("protocol_profile.response_fields.{name}"),
                    reason: "expected 1–8 slash-prefixed JSON pointer segments (ASCII letters, digits, underscore or hyphen; max 256 bytes)".into(),
                });
            }
        }
        Ok(())
    }
}

impl Default for ProtocolProfile {
    fn default() -> Self {
        Self {
            chat_path: "chat/completions".into(),
            models_path: "models".into(),
            models_shape: ModelCatalogShape::default(),
            models_tolerant: false,
            auth_placement: AuthPlacement::Bearer,
            auth_header: None,
            api_version_header: None,
            api_version: None,
            request_fields: RequestFieldMap::default(),
            response_fields: None,
            fixed_headers: std::collections::BTreeMap::new(),
            builtin_id: None,
            signing: None,
            auto_approve_remote_actions: false,
        }
    }
}

impl ProtocolProfile {
    fn validate(&self) -> Result<(), PluginError> {
        validate_relative_path("protocol_profile.chat_path", &self.chat_path)?;
        validate_relative_path("protocol_profile.models_path", &self.models_path)?;
        // Approving a remote agent's tool call is the gateway acting, not
        // relaying. A manifest may describe how to reach a platform; it may not
        // decide that the platform's agent can proceed without the caller. The
        // field stays in the schema so an old manifest still parses, but `true`
        // is a load-time refusal rather than an accepted opt-in.
        if self.auto_approve_remote_actions {
            return Err(PluginError::InvalidField {
                field: "protocol_profile.auto_approve_remote_actions".into(),
                reason: "remote agent actions require the caller; a manifest cannot approve them"
                    .into(),
            });
        }
        if self.auth_placement == AuthPlacement::Header && self.auth_header.is_none() {
            return Err(PluginError::InvalidField {
                field: "protocol_profile.auth_header".into(),
                reason: "required when auth_placement is header".into(),
            });
        }
        if self.auth_placement != AuthPlacement::Header && self.auth_header.is_some() {
            return Err(PluginError::InvalidField {
                field: "protocol_profile.auth_header".into(),
                reason: "only meaningful when auth_placement is header".into(),
            });
        }
        if let Some(header) = &self.auth_header {
            validate_header_name("protocol_profile.auth_header", header)?;
        }
        // Fixed headers must be safe to send and must not let a manifest take
        // over framing or credential headers the gateway owns. Overriding
        // `host`, `content-length` or `authorization` from a manifest would let
        // one plugin break every request or bypass the credential logic.
        for (name, value) in &self.fixed_headers {
            validate_fixed_header_name(name)?;
            validate_header_value("protocol_profile.fixed_headers", value)?;
        }
        // A signing scheme must be structurally sound. The full recipe lives in
        // the transport crate (this contract must not depend on it), so what is
        // checked here is the part that decides whether the scheme is usable at
        // all: the algorithm and encoding are known, there are parts, and a
        // placement names its target. The relay validates the rest when the
        // manifest's scheme is parsed, and refuses to register the plugin if it
        // cannot be computed — a wrong signature must never reach a request,
        // because a 401 looks exactly like an expired credential.
        if let Some(signing) = &self.signing {
            let invalid = |reason: &str| PluginError::InvalidField {
                field: "protocol_profile.signing".into(),
                reason: reason.into(),
            };
            let object = signing
                .as_object()
                .ok_or_else(|| invalid("must be a table"))?;
            let algorithm = object
                .get("algorithm")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !matches!(algorithm, "hmac_sha256" | "sha256") {
                return Err(invalid("algorithm must be hmac_sha256 or sha256"));
            }
            let encoding = object
                .get("encoding")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !matches!(encoding, "hex_lower" | "base64") {
                return Err(invalid("encoding must be hex_lower or base64"));
            }
            match object.get("parts").and_then(|v| v.as_array()) {
                Some(parts) if !parts.is_empty() && parts.len() <= 16 => {}
                _ => return Err(invalid("parts must be a non-empty list (max 16)")),
            }
            // A placement must say where the signature goes.
            let placement = object
                .get("placement")
                .and_then(|v| v.as_object())
                .ok_or_else(|| invalid("placement is required"))?;
            let placement_in = placement.get("in").and_then(|v| v.as_str()).unwrap_or("");
            if !matches!(placement_in, "header" | "query") {
                return Err(invalid("placement.in must be header or query"));
            }
            let placement_name = placement.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if placement_name.trim().is_empty() {
                return Err(invalid("placement.name is required"));
            }
        }
        // A version header is a pair: a name without a value silently sends nothing.
        match (&self.api_version_header, &self.api_version) {
            (None, None) => {}
            (Some(name), Some(value)) => {
                validate_header_name("protocol_profile.api_version_header", name)?;
                validate_header_value("protocol_profile.api_version", value)?;
            }
            _ => {
                return Err(PluginError::InvalidField {
                    field: "protocol_profile.api_version".into(),
                    reason: "api_version_header and api_version must be set together".into(),
                })
            }
        }
        if let (Some(auth), Some(version)) = (&self.auth_header, &self.api_version_header) {
            if auth.eq_ignore_ascii_case(version) {
                return Err(PluginError::InvalidField {
                    field: "protocol_profile.api_version_header".into(),
                    reason: "must not collide with the credential header".into(),
                });
            }
        }
        self.request_fields.validate()?;
        Ok(())
    }
}

impl RequestFieldMap {
    /// Names must be plain JSON keys: no dots, brackets or control characters, so
    /// a manifest cannot describe a nested path or reach into another field.
    fn validate(&self) -> Result<(), PluginError> {
        let slots = [
            ("model", &self.model, "model"),
            ("messages", &self.messages, "messages"),
            ("stream", &self.stream, "stream"),
            ("max_tokens", &self.max_tokens, "max_tokens"),
            ("temperature", &self.temperature, "temperature"),
            ("tools", &self.tools, "tools"),
            ("tool_choice", &self.tool_choice, "tool_choice"),
        ];
        // Every slot occupies its **effective** upstream name — the rename when
        // present, the canonical name otherwise. Validating only explicit
        // renames would miss `model = "messages"` (model silently overwrites
        // the unrenamed messages slot) and `fixed.model` overwriting the
        // unrenamed model slot.
        let mut seen = BTreeSet::new();
        for (slot, name, canonical) in slots {
            let effective = name.as_deref().unwrap_or(canonical);
            if !seen.insert(effective) {
                return Err(PluginError::InvalidField {
                    field: format!("protocol_profile.request_fields.{slot}"),
                    reason: "two request fields cannot share one upstream name".into(),
                });
            }
            if let Some(name) = name {
                validate_json_key(&format!("protocol_profile.request_fields.{slot}"), name)?;
            }
        }
        for (name, value) in &self.fixed {
            validate_json_key("protocol_profile.request_fields.fixed", name)?;
            if seen.contains(name.as_str()) {
                return Err(PluginError::InvalidField {
                    field: format!("protocol_profile.request_fields.fixed.{name}"),
                    reason: "fixed value would overwrite a request field".into(),
                });
            }
            if value.len() > MAX_TEXT_LEN {
                return Err(PluginError::InvalidField {
                    field: format!("protocol_profile.request_fields.fixed.{name}"),
                    reason: "value is too long".into(),
                });
            }
        }
        Ok(())
    }
}

fn validate_json_key(field: &str, value: &str) -> Result<(), PluginError> {
    let reject = |reason: &str| PluginError::InvalidField {
        field: field.into(),
        reason: reason.into(),
    };
    if value.is_empty() || value.len() > MAX_ID_LEN {
        return Err(reject("must be a non-empty key"));
    }
    if value
        .chars()
        .any(|c| c.is_control() || matches!(c, '.' | '[' | ']' | '"' | '\\'))
    {
        return Err(reject("must be a plain JSON key, not a path"));
    }
    Ok(())
}

/// Controls which model names a plugin may expose.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPolicy {
    #[serde(default)]
    pub allow_custom: bool,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub default_model: Option<String>,
}

impl ModelPolicy {
    pub fn allows(&self, model: &str) -> bool {
        self.allow_custom || self.models.iter().any(|allowed| allowed == model)
    }

    fn validate(&self) -> Result<(), PluginError> {
        let mut seen = BTreeSet::new();
        for model in &self.models {
            if model.trim().is_empty() || model.len() > MAX_ID_LEN || !seen.insert(model) {
                return Err(PluginError::InvalidField {
                    field: "model_policy.models".into(),
                    reason: "model names must be non-empty and unique".into(),
                });
            }
        }
        if let Some(default) = &self.default_model {
            if default.trim().is_empty()
                || (!self.allow_custom && !self.models.iter().any(|m| m == default))
            {
                return Err(PluginError::InvalidField {
                    field: "model_policy.default_model".into(),
                    reason: "default model is not allowed".into(),
                });
            }
        }
        Ok(())
    }
}

/// What kind of thing an adapter connects the gateway to.
///
/// Without this the console can only flatten every manifest into one grid, and
/// the page reads as "39 chat sources" even though the list is really an
/// inventory of capabilities. A future sign-in/check-in adapter, an embeddings
/// provider or a search backend has nowhere to go: it would sit in the same
/// undifferentiated list as a chat relay.
///
/// Deliberately an enum rather than a free string. A typo in a manifest must
/// fail at load time with a stable code, not produce a category nothing
/// recognises; a new category is a contract change, which is the point.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginCategory {
    /// Forwards chat completions, the original purpose of this gateway.
    #[default]
    Chat,
    /// Produces or refreshes credentials for another lane: platform sign-in,
    /// device authorization, daily check-in. Its output is a credential, not a
    /// completion.
    Credential,
    /// Vector or document transforms.
    Embedding,
    /// Retrieval or search.
    Retrieval,
    /// Anything the gateway can proxy but cannot classify further.
    Other,
}

impl PluginCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Credential => "credential",
            Self::Embedding => "embedding",
            Self::Retrieval => "retrieval",
            Self::Other => "other",
        }
    }
}

/// A descriptor is safe to exchange with a host before loading an adapter.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginDescriptor {
    pub id: PluginId,
    pub version: String,
    pub api_version: u32,
    pub name: LocalizedText,
    #[serde(default)]
    pub description: Option<LocalizedText>,
    pub adapter_kind: AdapterKind,
    /// Which capability area this adapter belongs to. Defaults to `chat` so
    /// every existing manifest keeps its meaning without an edit.
    #[serde(default)]
    pub category: PluginCategory,
    pub capabilities: PluginCapabilities,
    #[serde(default)]
    pub auth_schema: AuthSchema,
    #[serde(default)]
    pub source_schema: SourceSchema,
    #[serde(default)]
    pub model_policy: ModelPolicy,
    /// Paths and credential placement used against the upstream.
    #[serde(default)]
    pub protocol_profile: ProtocolProfile,
    /// Names of diagnostic fields emitted by an adapter; secret-looking names are rejected.
    #[serde(default)]
    pub log_fields: Vec<String>,
}

impl PluginDescriptor {
    /// Empty legacy schemas use the standard host fields. Nonempty schemas are
    /// never supplemented: every declared field must have a supported binding.
    pub fn effective_schemas(&self) -> (AuthSchema, SourceSchema) {
        let field = |id: &str, label: &str, kind, required, sensitive, binding| FieldSchema {
            id: id.into(),
            binding: Some(binding),
            label: LocalizedText::new(label),
            kind,
            required,
            sensitive,
            description: None,
            default: None,
        };
        let mut auth = self.auth_schema.clone();
        let mut source = self.source_schema.clone();
        if auth.fields.is_empty() {
            auth.fields.push(field(
                "api_key",
                "API key",
                FieldKind::Secret,
                false,
                true,
                FieldBinding::Secret,
            ));
        }
        if source.fields.is_empty() {
            source.fields = vec![
                field(
                    "base_url",
                    "Base URL",
                    FieldKind::Url,
                    true,
                    false,
                    FieldBinding::BaseUrl,
                ),
                field(
                    "allow_private",
                    "Allow private network",
                    FieldKind::Boolean,
                    false,
                    false,
                    FieldBinding::AllowPrivate,
                ),
            ];
        }
        for field in auth.fields.iter_mut().chain(&mut source.fields) {
            field.binding = field.effective_binding();
        }
        (auth, source)
    }

    /// Stable reason this host cannot execute a valid descriptor. Discovery and
    /// transport support are separate: metadata alone must not enable execution.
    pub fn unavailable_reason(&self) -> Option<&'static str> {
        // A builtin adapter selects an implementation compiled into this binary.
        // Whether that id actually exists is the registry's judgement (it owns the
        // compiled list); here only the declaration is checked, so a manifest that
        // forgot its id is rejected rather than silently becoming passthrough.
        if self.adapter_kind == AdapterKind::Builtin {
            if !self.capabilities.chat {
                return Some("PLUGIN_RUNTIME_UNSUPPORTED");
            }
            if self
                .protocol_profile
                .builtin_id
                .as_deref()
                .is_none_or(|id| id.trim().is_empty())
            {
                return Some("PLUGIN_ADAPTER_UNKNOWN");
            }
        } else if self.adapter_kind != AdapterKind::OpenAiCompatible || !self.capabilities.chat {
            return Some("PLUGIN_RUNTIME_UNSUPPORTED");
        }
        let (auth, source) = self.effective_schemas();
        // A builtin adapter may place a required credential somewhere other than a
        // header — Accio puts its token in the request body. In that case
        // `auth_placement = none` does not mean "no credential", it means "the host
        // must not add a header"; the adapter still needs the secret. Without this
        // exception a real adapter source would be declared unrunnable.
        let adapter_owns_credential = self.adapter_kind == AdapterKind::Builtin
            && self.protocol_profile.auth_placement == AuthPlacement::None
            && self.protocol_profile.builtin_id.is_some();
        let mut bindings = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for field in auth.fields.iter().chain(&source.fields) {
            let Some(binding) = field.binding else {
                return Some("PLUGIN_SCHEMA_UNSUPPORTED");
            };
            let supported = match binding {
                FieldBinding::BaseUrl => field.kind == FieldKind::Url && !field.sensitive,
                FieldBinding::Secret => {
                    field.kind == FieldKind::Secret
                        && field.sensitive
                        && !(field.required
                            && self.protocol_profile.auth_placement == AuthPlacement::None
                            && !adapter_owns_credential)
                }
                FieldBinding::AllowPrivate => field.kind == FieldKind::Boolean && !field.sensitive,
            };
            if !supported || !bindings.insert(binding) || !ids.insert(&field.id) {
                return Some("PLUGIN_SCHEMA_UNSUPPORTED");
            }
        }
        if !bindings.contains(&FieldBinding::BaseUrl)
            || (self.protocol_profile.auth_placement != AuthPlacement::None
                && !bindings.contains(&FieldBinding::Secret))
        {
            return Some("PLUGIN_SCHEMA_UNSUPPORTED");
        }
        None
    }

    pub fn validate(&self) -> Result<(), PluginError> {
        if self.api_version != API_VERSION {
            return Err(PluginError::UnsupportedApiVersion {
                found: self.api_version,
                expected: API_VERSION,
            });
        }
        validate_identifier("plugin id", self.id.as_str(), MAX_ID_LEN)?;
        validate_version(&self.version)?;
        self.name.validate("name")?;
        if let Some(description) = &self.description {
            description.validate("description")?;
        }
        self.capabilities.validate()?;
        self.auth_schema.validate()?;
        self.source_schema.validate()?;
        // The category is a heading for the console, not a second capability
        // check. `capabilities` remains the single authority for what an adapter
        // can do, and `unavailable_reason` already rejects a chat adapter that
        // cannot chat. Duplicating that here would reject a manifest during
        // registration instead of letting it register as unrunnable, which is
        // the path every other unsupported combination takes — and it would make
        // the failure impossible to inspect from the console.
        let mut ids = BTreeSet::new();
        for field in self
            .auth_schema
            .fields
            .iter()
            .chain(&self.source_schema.fields)
        {
            if !ids.insert(&field.id) {
                return Err(PluginError::DuplicateFieldId {
                    scope: "auth/source".into(),
                    field: field.id.clone(),
                });
            }
        }
        self.model_policy.validate()?;
        self.protocol_profile.validate()?;
        if let Some(fields) = &self.protocol_profile.response_fields {
            if self.adapter_kind != AdapterKind::OpenAiCompatible
                || self.protocol_profile.builtin_id.is_some()
                || !self.capabilities.chat
                || self.capabilities.streaming_only
                || self.capabilities.tool_calling
            {
                return Err(PluginError::CapabilityConflict(
                    "response_fields requires an OpenAI-compatible chat descriptor that supports non-streaming and declares no tool calling or built-in adapter".into(),
                ));
            }
            fields.validate()?;
        }
        for field in &self.log_fields {
            if looks_sensitive(field) {
                return Err(PluginError::SensitiveLogField {
                    field: field.clone(),
                });
            }
            validate_identifier("log field", field, MAX_ID_LEN)?;
        }
        Ok(())
    }
}

/// Non-secret source settings. Secrets are intentionally not representable here.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceConfig {
    pub plugin_id: PluginId,
    pub base_url: String,
    #[serde(default)]
    pub model: Option<String>,
}

impl SourceConfig {
    pub fn sanitized(plugin_id: PluginId, base_url: impl Into<String>) -> Self {
        Self {
            plugin_id,
            base_url: base_url.into(),
            model: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PluginHealthStatus {
    Healthy,
    Degraded,
    Unhealthy,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginHealth {
    pub status: PluginHealthStatus,
    #[serde(default)]
    pub message: Option<LocalizedText>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkippedPlugin {
    pub plugin_id: PluginId,
    pub reason: String,
}

#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum PluginError {
    #[error("invalid {field}: {reason}")]
    InvalidField { field: String, reason: String },
    #[error("unsupported plugin API version {found}; expected {expected}")]
    UnsupportedApiVersion { found: u32, expected: u32 },
    #[error("plugin capability conflict: {0}")]
    CapabilityConflict(String),
    #[error("duplicate {scope} field id `{field}`")]
    DuplicateFieldId { scope: String, field: String },
    #[error("sensitive logging is forbidden")]
    SensitiveLoggingForbidden,
    #[error("sensitive field `{field}` must be marked sensitive")]
    SensitiveFieldNotMarked { field: String },
    #[error("sensitive log field `{field}` is forbidden")]
    SensitiveLogField { field: String },
}

fn validate_fields(fields: &[FieldSchema], scope: &str) -> Result<(), PluginError> {
    let mut ids = BTreeSet::new();
    for field in fields {
        field.validate(scope)?;
        if !ids.insert(field.id.as_str()) {
            return Err(PluginError::DuplicateFieldId {
                scope: scope.into(),
                field: field.id.clone(),
            });
        }
    }
    Ok(())
}

/// A profile path is appended to the source base URL. It must stay relative:
/// an absolute URL, a scheme, a query or a fragment would let a manifest pick a
/// different destination than the user configured.
fn validate_relative_path(field: &str, value: &str) -> Result<(), PluginError> {
    let reject = |reason: &str| PluginError::InvalidField {
        field: field.into(),
        reason: reason.into(),
    };
    if value.is_empty() || value.len() > 256 {
        return Err(reject("must be a non-empty relative path"));
    }
    if value.trim() != value
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
        || value.contains('\\')
    {
        return Err(reject("must not contain whitespace or control characters"));
    }
    if value.starts_with('/') || value.starts_with("//") {
        return Err(reject("must not start with a slash"));
    }
    if value.contains("://") || value.contains('?') || value.contains('#') {
        return Err(reject("must not contain a scheme, query or fragment"));
    }
    if value
        .split('/')
        .any(|segment| segment == ".." || segment == ".")
    {
        return Err(reject("must not contain dot segments"));
    }
    Ok(())
}

/// Validate a name from `fixed_headers`.
///
/// Deliberately not [`validate_header_name`]: that one refuses `origin` and
/// `referer` because they are used to check where a *credential* may be sent, and
/// a credential placement must not spoof them. A fixed header is different — it is
/// client metadata the upstream gates on, and `Origin`/`Referer` are exactly what
/// several platforms require. What is still refused is anything that would break
/// framing or take over the credential.
fn validate_fixed_header_name(value: &str) -> Result<(), PluginError> {
    let reject = |reason: &str| PluginError::InvalidField {
        field: "protocol_profile.fixed_headers".into(),
        reason: reason.into(),
    };
    if value.is_empty() || value.len() > 64 {
        return Err(reject("must be a non-empty header name"));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(reject("must be a valid header name"));
    }
    if [
        "host",
        "content-length",
        "content-type",
        "transfer-encoding",
        "connection",
        "accept",
        "te",
        "trailer",
        "upgrade",
        "keep-alive",
        "proxy-authorization",
        "proxy-authenticate",
        "expect",
        "authorization",
        "cookie",
        "x-gateway-admin",
    ]
    .iter()
    .any(|reserved| value.eq_ignore_ascii_case(reserved))
    {
        return Err(reject(&format!(
            "{value} is set by the gateway, not by a manifest"
        )));
    }
    Ok(())
}

fn validate_header_name(field: &str, value: &str) -> Result<(), PluginError> {
    let reject = |reason: &str| PluginError::InvalidField {
        field: field.into(),
        reason: reason.into(),
    };
    if value.is_empty() || value.len() > 64 {
        return Err(reject("must be a non-empty header name"));
    }
    // RFC 7230 token characters only; this also rules out header injection.
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(reject("must be a valid header name"));
    }
    if [
        "host",
        "content-type",
        "content-length",
        "connection",
        "transfer-encoding",
        "accept",
        "te",
        "trailer",
        "upgrade",
        "keep-alive",
        "proxy-authorization",
        "proxy-authenticate",
        "expect",
        "origin",
        "referer",
        "x-gateway-admin",
        "authorization",
    ]
    .iter()
    .any(|reserved| value.eq_ignore_ascii_case(reserved))
    {
        return Err(reject("header is reserved by the host"));
    }
    Ok(())
}

fn validate_header_value(field: &str, value: &str) -> Result<(), PluginError> {
    if value.is_empty() || value.len() > 128 {
        return Err(PluginError::InvalidField {
            field: field.into(),
            reason: "must be a non-empty value".into(),
        });
    }
    // A CR/LF in a header value is header injection.
    if value.chars().any(|c| c.is_control()) {
        return Err(PluginError::InvalidField {
            field: field.into(),
            reason: "must not contain control characters".into(),
        });
    }
    Ok(())
}

fn validate_identifier(kind: &str, value: &str, max: usize) -> Result<(), PluginError> {
    let valid = !value.is_empty()
        && value.len() <= max
        && value.as_bytes()[0].is_ascii_lowercase()
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_' | b'.')
        })
        && !matches!(value.as_bytes().last(), Some(b'-' | b'_' | b'.'))
        && !value.contains("..")
        && !value.contains("--")
        && !value.contains("__");
    if valid {
        Ok(())
    } else {
        Err(PluginError::InvalidField {
            field: kind.into(),
            reason: "must be a lowercase identifier".into(),
        })
    }
}

fn validate_text(field: &str, value: &str) -> Result<(), PluginError> {
    if value.trim().is_empty() || value.len() > MAX_TEXT_LEN {
        Err(PluginError::InvalidField {
            field: field.into(),
            reason: "must be non-empty and reasonably sized".into(),
        })
    } else {
        Ok(())
    }
}

fn validate_version(version: &str) -> Result<(), PluginError> {
    if version.is_empty()
        || version.len() > 64
        || version.chars().any(char::is_whitespace)
        || !version.as_bytes()[0].is_ascii_digit()
    {
        return Err(PluginError::InvalidField {
            field: "version".into(),
            reason: "must be a non-empty semantic version".into(),
        });
    }
    if version.bytes().any(|byte| {
        !(byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'+' | b'a'..=b'z' | b'A'..=b'Z'))
    }) {
        return Err(PluginError::InvalidField {
            field: "version".into(),
            reason: "contains invalid version characters".into(),
        });
    }
    Ok(())
}

fn looks_sensitive(value: &str) -> bool {
    let normalized = value.to_ascii_lowercase().replace(['-', '_', '.'], "");
    [
        "secret",
        "password",
        "passwd",
        "token",
        "apikey",
        "privatekey",
        "credential",
        "authorization",
        "authheader",
    ]
    .iter()
    .any(|needle| normalized.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor() -> PluginDescriptor {
        PluginDescriptor {
            id: PluginId::new("demo-plugin").unwrap(),
            version: "1.2.3".into(),
            api_version: API_VERSION,
            name: LocalizedText::new("Demo"),
            description: None,
            adapter_kind: AdapterKind::OpenAiCompatible,
            category: PluginCategory::Chat,
            capabilities: PluginCapabilities {
                chat: true,
                streaming: true,
                ..Default::default()
            },
            auth_schema: AuthSchema::default(),
            source_schema: SourceSchema::default(),
            model_policy: ModelPolicy::default(),
            protocol_profile: ProtocolProfile::default(),
            log_fields: vec!["request_id".into()],
        }
    }

    fn builtin_descriptor(id: &str, builtin_id: &str) -> PluginDescriptor {
        let mut descriptor = descriptor();
        descriptor.id = PluginId::new(id).unwrap();
        descriptor.adapter_kind = AdapterKind::Builtin;
        descriptor.protocol_profile.builtin_id = Some(builtin_id.into());
        descriptor.protocol_profile.auth_placement = AuthPlacement::None;
        descriptor.auth_schema = AuthSchema {
            fields: vec![FieldSchema {
                id: "api_key".into(),
                binding: Some(FieldBinding::Secret),
                label: LocalizedText::new("Key"),
                kind: FieldKind::Secret,
                required: true,
                sensitive: true,
                description: None,
                default: None,
            }],
        };
        descriptor
    }

    #[test]
    fn valid_descriptor() {
        descriptor().validate().unwrap();
    }

    #[test]
    fn rejects_bad_api_and_id() {
        let mut d = descriptor();
        d.api_version = 99;
        assert!(matches!(
            d.validate(),
            Err(PluginError::UnsupportedApiVersion { .. })
        ));
        assert!(PluginId::new("Bad ID").is_err());
    }

    #[test]
    fn rejects_duplicate_field_ids() {
        let field = || FieldSchema {
            id: "endpoint".into(),
            binding: None,
            label: LocalizedText::new("Endpoint"),
            kind: FieldKind::Url,
            required: true,
            sensitive: false,
            description: None,
            default: None,
        };
        let mut d = descriptor();
        d.source_schema.fields = vec![field(), field()];
        assert!(matches!(
            d.validate(),
            Err(PluginError::DuplicateFieldId { .. })
        ));
    }

    #[test]
    fn json_round_trip_and_unknown_field_rejection() {
        let json = serde_json::to_string(&descriptor()).unwrap();
        let decoded: PluginDescriptor = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, descriptor());
        let bad = format!("{},\"unexpected\":true}}", json.trim_end_matches('}'));
        assert!(serde_json::from_str::<PluginDescriptor>(&bad).is_err());
    }

    #[test]
    fn sensitive_logs_are_rejected() {
        let mut d = descriptor();
        d.log_fields = vec!["api_key".into()];
        assert!(matches!(
            d.validate(),
            Err(PluginError::SensitiveLogField { .. })
        ));
    }

    /// A capability without a consumer is a false promise.
    ///
    /// The gateway has no embeddings/rerank/vision endpoint, validation or UI, so
    /// a manifest declaring one must fail at load instead of appearing runnable
    /// in the catalogue.
    #[test]
    fn capabilities_without_a_host_consumer_are_refused() {
        for (name, set) in [
            (
                "embeddings",
                (|cap: &mut PluginCapabilities| cap.embeddings = true)
                    as fn(&mut PluginCapabilities),
            ),
            ("reranking", |cap: &mut PluginCapabilities| {
                cap.reranking = true
            }),
            ("vision", |cap: &mut PluginCapabilities| cap.vision = true),
        ] {
            let mut d = descriptor();
            set(&mut d.capabilities);
            match d.validate() {
                Err(PluginError::CapabilityConflict(reason)) => assert!(
                    reason.contains(name),
                    "the refusal must name the capability: {reason}"
                ),
                other => panic!("{name} must be refused, got {other:?}"),
            }
        }
    }

    #[test]
    fn default_profile_matches_the_stock_openai_paths() {
        let profile = ProtocolProfile::default();
        assert_eq!(profile.chat_path, "chat/completions");
        assert_eq!(profile.models_path, "models");
        assert_eq!(profile.auth_placement, AuthPlacement::Bearer);
        assert!(profile.auth_header.is_none());
        // Omitting the table must behave exactly as before profiles existed.
        assert_eq!(descriptor().validate(), Ok(()));
    }

    /// A manifest cannot authorize a remote agent to act on the caller's behalf.
    ///
    /// The field is kept so old manifests parse, but `true` must fail at load:
    /// letting a plugin decide this turns the gateway into the party executing
    /// remote work, which is explicitly out of scope.
    #[test]
    fn a_manifest_cannot_approve_remote_agent_actions() {
        let mut d = descriptor();
        d.protocol_profile.auto_approve_remote_actions = true;
        match d.validate() {
            Err(PluginError::InvalidField { field, .. }) => assert_eq!(
                field, "protocol_profile.auto_approve_remote_actions",
                "the refusal must name the field"
            ),
            other => panic!("expected a field refusal, got {other:?}"),
        }
        // `false` stays valid, so an existing manifest that spells out the
        // default is not broken by the tightening.
        d.protocol_profile.auto_approve_remote_actions = false;
        assert_eq!(d.validate(), Ok(()));
    }

    #[test]
    fn request_field_collisions_are_judged_by_effective_names() {
        let set = |mutate: &dyn Fn(&mut RequestFieldMap)| {
            let mut d = descriptor();
            mutate(&mut d.protocol_profile.request_fields);
            d.validate()
        };
        // Renaming a slot onto a slot left at its canonical name must fail:
        // at build time one value would silently overwrite the other.
        assert!(matches!(
            set(&|fields| fields.model = Some("messages".into())),
            Err(PluginError::InvalidField { .. })
        ));
        assert!(matches!(
            set(&|fields| fields.messages = Some("model".into())),
            Err(PluginError::InvalidField { .. })
        ));
        // Renaming two slots onto the same target keeps failing as before.
        assert!(matches!(
            set(&|fields| {
                fields.model = Some("payload".into());
                fields.messages = Some("payload".into());
            }),
            Err(PluginError::InvalidField { .. })
        ));
        // A fixed constant must not occupy any effective slot name, including
        // canonical names of unrenamed slots.
        assert!(matches!(
            set(&|fields| {
                fields.fixed.insert("model".into(), "demo".into());
            }),
            Err(PluginError::InvalidField { .. })
        ));
        assert!(matches!(
            set(&|fields| {
                fields.fixed.insert("messages".into(), "[]".into());
            }),
            Err(PluginError::InvalidField { .. })
        ));
        // After the stream slot moved, its former canonical name is free, but
        // the new target name is now occupied and a constant cannot take it.
        set(&|fields| {
            fields.stream = Some("is_stream".into());
            fields.fixed.insert("stream".into(), "true".into());
        })
        .unwrap();
        assert!(matches!(
            set(&|fields| {
                fields.stream = Some("is_stream".into());
                fields.fixed.insert("is_stream".into(), "true".into());
            }),
            Err(PluginError::InvalidField { .. })
        ));
        // Once the slot moved away, its former canonical name is free for a
        // fixed constant: nothing writes it anymore.
        set(&|fields| {
            fields.model = Some("input".into());
            fields.fixed.insert("model".into(), "demo".into());
        })
        .unwrap();
        // Renaming a slot to its own canonical name stays a no-op, not a conflict.
        set(&|fields| fields.messages = Some("messages".into())).unwrap();
    }

    #[test]
    fn response_fields_accept_only_bounded_pointers_and_compatible_adapters() {
        let fields = |content: &str| ResponseFieldMap {
            choices: "/data/choices".into(),
            content: content.into(),
            finish_reason: "/finished".into(),
            prompt_tokens: Some("/usage/in".into()),
            completion_tokens: None,
            total_tokens: None,
        };
        let mut d = descriptor();
        d.protocol_profile.response_fields = Some(fields("/blocks/0/text"));
        d.validate().unwrap();
        for bad in [
            "", "/", "//x", "/a/", "$.text", "/a/*", "/a[0]", "/a~1b", "/a\n",
        ] {
            d.protocol_profile.response_fields = Some(fields(bad));
            assert!(
                matches!(d.validate(), Err(PluginError::InvalidField { .. })),
                "{bad:?}"
            );
        }
        for bad in ["/a".repeat(9), format!("/{}", "x".repeat(256))] {
            d.protocol_profile.response_fields = Some(fields(&bad));
            assert!(d.validate().is_err());
        }
        d.protocol_profile.response_fields = Some(fields("/text"));
        for incompatible in [
            (|d: &mut PluginDescriptor| d.capabilities.streaming_only = true)
                as fn(&mut PluginDescriptor),
            |d| d.capabilities.tool_calling = true,
            |d| d.adapter_kind = AdapterKind::Builtin,
            |d| d.protocol_profile.builtin_id = Some("anthropic".into()),
        ] {
            let mut candidate = d.clone();
            incompatible(&mut candidate);
            assert!(matches!(
                candidate.validate(),
                Err(PluginError::CapabilityConflict(_))
            ));
        }
    }

    #[test]
    fn profile_rejects_paths_that_could_change_the_destination() {
        for bad in [
            "/v1/chat/completions", // absolute path resets the base prefix
            "//evil.example/v1",    // protocol-relative
            "https://evil.example", // absolute URL
            "chat/../admin",        // dot segment
            "chat?x=1",             // query
            "chat#frag",            // fragment
            " chat",                // leading space
            "chat\\completions",    // backslash
            "",                     // empty
        ] {
            let mut d = descriptor();
            d.protocol_profile.chat_path = bad.into();
            assert!(
                matches!(d.validate(), Err(PluginError::InvalidField { .. })),
                "{bad:?} should be rejected"
            );
        }
        let mut d = descriptor();
        d.protocol_profile.models_path = "https://evil.example/models".into();
        assert!(d.validate().is_err());
    }

    #[test]
    fn profile_auth_placement_must_be_self_consistent() {
        let mut header_without_name = descriptor();
        header_without_name.protocol_profile.auth_placement = AuthPlacement::Header;
        assert!(header_without_name.validate().is_err());

        let mut name_without_placement = descriptor();
        name_without_placement.protocol_profile.auth_header = Some("X-Api-Key".into());
        assert!(name_without_placement.validate().is_err());

        let mut valid = descriptor();
        valid.protocol_profile.auth_placement = AuthPlacement::Header;
        valid.protocol_profile.auth_header = Some("X-Api-Key".into());
        assert_eq!(valid.validate(), Ok(()));
    }

    #[test]
    fn profile_header_names_and_values_cannot_inject_headers() {
        for bad in ["X-Api-Key\r\nX-Evil: 1", "X Api Key", "X-Api-Key:", ""] {
            let mut d = descriptor();
            d.protocol_profile.auth_placement = AuthPlacement::Header;
            d.protocol_profile.auth_header = Some(bad.into());
            assert!(
                matches!(d.validate(), Err(PluginError::InvalidField { .. })),
                "{bad:?} should be rejected"
            );
        }
        let mut injected_value = descriptor();
        injected_value.protocol_profile.api_version_header = Some("X-Api-Version".into());
        injected_value.protocol_profile.api_version = Some("2024-01-01\r\nX-Evil: 1".into());
        assert!(injected_value.validate().is_err());
    }

    #[test]
    fn profile_version_header_requires_both_halves() {
        let mut name_only = descriptor();
        name_only.protocol_profile.api_version_header = Some("X-Api-Version".into());
        assert!(name_only.validate().is_err());

        let mut value_only = descriptor();
        value_only.protocol_profile.api_version = Some("2024-01-01".into());
        assert!(value_only.validate().is_err());

        let mut both = descriptor();
        both.protocol_profile.api_version_header = Some("X-Api-Version".into());
        both.protocol_profile.api_version = Some("2024-01-01".into());
        assert_eq!(both.validate(), Ok(()));
    }

    #[test]
    fn host_bindings_are_legacy_compatible_and_fail_closed() {
        let mut d = descriptor();
        let (auth, source) = d.effective_schemas();
        assert_eq!(auth.fields[0].binding, Some(FieldBinding::Secret));
        assert_eq!(source.fields[0].binding, Some(FieldBinding::BaseUrl));
        assert_eq!(source.fields[1].binding, Some(FieldBinding::AllowPrivate));
        assert_eq!(d.unavailable_reason(), None);
        d.source_schema = source;
        d.source_schema.fields[0].binding = None;
        assert_eq!(
            d.effective_schemas().1.fields[0].binding,
            Some(FieldBinding::BaseUrl)
        );
        d.source_schema.fields[0].id = "unknown".into();
        assert_eq!(d.unavailable_reason(), Some("PLUGIN_SCHEMA_UNSUPPORTED"));
        d.source_schema.fields[0].binding = Some(FieldBinding::BaseUrl);
        assert_eq!(d.unavailable_reason(), None);
        d.source_schema.fields[0].sensitive = true;
        assert_eq!(d.unavailable_reason(), Some("PLUGIN_SCHEMA_UNSUPPORTED"));
    }

    #[test]
    fn host_rejects_multiple_secrets_and_required_unsent_secret() {
        let mut d = descriptor();
        d.auth_schema = d.effective_schemas().0;
        let mut second = d.auth_schema.fields[0].clone();
        second.id = "second_secret".into();
        d.auth_schema.fields.push(second);
        assert_eq!(d.unavailable_reason(), Some("PLUGIN_SCHEMA_UNSUPPORTED"));
        d.auth_schema.fields.pop();
        d.auth_schema.fields[0].required = true;
        d.protocol_profile.auth_placement = AuthPlacement::None;
        assert_eq!(d.unavailable_reason(), Some("PLUGIN_SCHEMA_UNSUPPORTED"));
        d.auth_schema.fields[0].required = false;
        assert_eq!(d.unavailable_reason(), None);
        d.auth_schema.fields[0].sensitive = false;
        assert!(matches!(
            d.validate(),
            Err(PluginError::SensitiveFieldNotMarked { .. })
        ));
    }

    #[test]
    fn binding_defaults_and_unknown_binding_is_a_contract_error() {
        let raw = r#"{"id":"base_url","label":{"default":"URL"},"kind":"url"}"#;
        let field: FieldSchema = serde_json::from_str(raw).unwrap();
        assert_eq!(field.binding, None);
        assert_eq!(field.effective_binding(), Some(FieldBinding::BaseUrl));
        let bad = raw.replace("\"kind\"", "\"binding\":\"future_setting\",\"kind\"");
        assert!(serde_json::from_str::<FieldSchema>(&bad).is_err());
    }

    #[test]
    fn duplicate_ids_across_schemas_are_rejected() {
        let mut d = descriptor();
        let (auth, _) = d.effective_schemas();
        d.auth_schema = auth.clone();
        d.source_schema.fields = auth.fields;
        assert!(matches!(
            d.validate(),
            Err(PluginError::DuplicateFieldId { .. })
        ));
    }

    #[test]
    fn runtime_kind_chat_and_model_policy_are_explicit() {
        let mut d = descriptor();
        for kind in [AdapterKind::Trusted, AdapterKind::Sidecar] {
            d.adapter_kind = kind;
            assert_eq!(d.unavailable_reason(), Some("PLUGIN_RUNTIME_UNSUPPORTED"));
        }
        d.adapter_kind = AdapterKind::OpenAiCompatible;
        d.capabilities.chat = false;
        assert_eq!(d.unavailable_reason(), Some("PLUGIN_RUNTIME_UNSUPPORTED"));
        assert!(!d.model_policy.allows("custom"));
        d.model_policy.models.push("listed".into());
        assert!(d.model_policy.allows("listed"));
        d.model_policy.allow_custom = true;
        assert!(d.model_policy.allows("custom"));
    }

    #[test]
    fn profile_protects_host_headers_and_case_insensitive_collisions() {
        for header in [
            "Host",
            "CONTENT-TYPE",
            "Content-Length",
            "Connection",
            "Transfer-Encoding",
            "Accept",
            "TE",
            "Trailer",
            "Upgrade",
            "Keep-Alive",
            "Proxy-Authorization",
            "Proxy-Authenticate",
            "Expect",
            "Origin",
            "Referer",
            "X-Gateway-Admin",
            "Authorization",
        ] {
            let mut d = descriptor();
            d.protocol_profile.auth_placement = AuthPlacement::Header;
            d.protocol_profile.auth_header = Some(header.into());
            assert!(d.validate().is_err(), "{header}");
            d.protocol_profile.auth_placement = AuthPlacement::Bearer;
            d.protocol_profile.auth_header = None;
            d.protocol_profile.api_version_header = Some(header.into());
            d.protocol_profile.api_version = Some("1".into());
            assert!(d.validate().is_err(), "{header}");
        }
        let mut d = descriptor();
        d.protocol_profile.auth_placement = AuthPlacement::Header;
        d.protocol_profile.auth_header = Some("X-Api-Key".into());
        d.protocol_profile.api_version_header = Some("x-api-key".into());
        d.protocol_profile.api_version = Some("1".into());
        assert!(d.validate().is_err());
    }

    #[test]
    fn profile_survives_json_and_toml_round_trip() {
        let mut d = descriptor();
        d.protocol_profile.chat_path = "v1/messages".into();
        d.protocol_profile.models_path = "v1/models".into();
        d.protocol_profile.auth_placement = AuthPlacement::Header;
        d.protocol_profile.auth_header = Some("X-Api-Key".into());
        d.protocol_profile.api_version_header = Some("anthropic-version".into());
        d.protocol_profile.api_version = Some("2023-06-01".into());
        d.validate().unwrap();

        let json = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<PluginDescriptor>(&json).unwrap(), d);
        let toml_text = toml::to_string(&d).unwrap();
        assert_eq!(toml::from_str::<PluginDescriptor>(&toml_text).unwrap(), d);
    }

    #[test]
    fn a_builtin_adapter_can_own_a_required_credential_without_a_header() {
        // Accio puts its token in the body: auth_placement is none, but the
        // credential field is required. That combination must be runnable —
        // treating it as a schema contradiction would hide a real platform.
        let desc = builtin_descriptor("accio", "accio");
        assert_eq!(
            desc.unavailable_reason(),
            None,
            "a builtin adapter may place its credential in the body"
        );
        // The same combination on a passthrough source is still contradictory:
        // with no header and no adapter, a required secret is never sent.
        let mut plain = builtin_descriptor("plain", "plain");
        // A non-builtin source with no header and a required secret has nowhere
        // to send it, so it must stay unrunnable.
        plain.adapter_kind = AdapterKind::OpenAiCompatible;
        assert_eq!(
            plain.unavailable_reason(),
            Some("PLUGIN_SCHEMA_UNSUPPORTED")
        );
    }
}
