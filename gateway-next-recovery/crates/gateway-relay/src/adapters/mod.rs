//! Built-in platform adapters.
//!
//! Some upstreams are not OpenAI-compatible in any useful sense: they take a
//! different request body, return a different stream shape, or need a token
//! exchange first. A manifest can describe *where* and *how to authenticate*, but
//! not how to translate a protocol — expressing that declaratively would produce a
//! configuration language as complex as the protocols it describes.
//!
//! So the translation lives in code, compiled into this binary, and a manifest
//! selects it by id. The split is deliberate:
//!
//! * the **manifest** owns the operator-facing parts: fields, capabilities, model
//!   list policy, and the endpoint paths;
//! * the **adapter** owns the protocol: how to build the upstream request, how to
//!   read one streamed frame, and how to turn the result into a chat completion.
//!
//! An adapter is not a scripting host. `AdapterKind::Builtin` with an id that has
//! no implementation is reported as unavailable rather than falling back to
//! passthrough, because a silent fallback would send OpenAI-shaped JSON to a
//! platform expecting something else and surface as an opaque upstream error.
//!
//! ## The three things an adapter must answer
//!
//! 1. **Build** — turn a canonical request into the upstream's body.
//! 2. **Read** — extract the assistant text (and tool calls, and a finish reason)
//!    from one streamed frame. Many platforms send *cumulative* snapshots rather
//!    than deltas, so "read a frame" is not the same as "parse a delta".
//! 3. **Pack** — assemble what was read into a chat completion.
//!
//! Kept as one trait rather than three so an implementation cannot accidentally
//! mix conventions between them.

use gateway_domain::{CanonicalRequest, Usage};

pub mod accio;
pub mod anthropic;
pub mod autoclaw;
pub mod cloudcode;
pub mod commandcode;
pub mod coze;
pub mod deepseek;
pub mod deepseek_patch;
pub mod deepseek_pow;
pub mod devin;
pub mod doubao;
pub mod glm;
pub mod kiro;
pub mod kuku;
pub mod md5;
pub mod metaso;
pub mod mimo;
pub mod monkeycode;
pub mod opencode;
pub mod orcaterm;
pub mod qoder;
pub mod qoder_cosy;
pub mod qwen;
pub mod trae;
pub mod yuanbao;

/// `count` hex characters of fresh randomness.
///
/// Shared by adapters that need a nonce. Not derived from the credential: a nonce
/// that repeats is a replay signature.
pub(crate) fn random_hex(count: usize) -> String {
    use rand::RngCore;
    let mut bytes = vec![0u8; count.div_ceil(2)];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let mut out: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    out.truncate(count);
    out
}
use serde_json::Value;

/// What one streamed frame contributed.
///
/// Deliberately *not* an incremental delta. A platform that sends cumulative
/// snapshots would have to be converted to deltas by the adapter, and doing that
/// inside the trait would force every adapter to keep state for it. Instead the
/// adapter reports the text it saw and whether that text was the whole answer so
/// far; the caller decides how to present it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// Assistant text visible in this frame, as the platform expressed it.
    pub text: Option<String>,
    /// True when `text` is the full answer so far rather than the newest piece.
    ///
    /// The caller keeps only the latest value in that case. This is the single
    /// most common incompatibility among the platforms this gateway covers, so it
    /// is explicit rather than inferred.
    pub cumulative: bool,
    /// A tool call the platform announced, already in canonical shape.
    pub tool_calls: Vec<Value>,
    /// A non-empty finish reason, when this frame is terminal.
    pub finish_reason: Option<String>,
    /// Usage, when the platform reports it.
    pub usage: Option<Usage>,
}

/// One tool call being assembled across frames.
///
/// Anthropic announces a `tool_use` block in `content_block_start` (id and name)
/// and then sends the arguments as `input_json_delta` fragments keyed by the
/// vendor's content-block index. `block` is that vendor index; `index` is the
/// OpenAI `tool_calls[].index` the block maps to (the Nth tool block of the
/// message, regardless of how many text blocks precede it).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolBlock {
    /// The vendor's content-block index (`content_block_*.index`).
    pub block: u64,
    /// The OpenAI `tool_calls[].index` this block maps to.
    pub index: u64,
    /// The tool call id announced at block start.
    pub id: String,
    /// The tool name announced at block start.
    pub name: String,
    /// Argument fragments accumulated so far (`input_json_delta.partial_json`).
    pub arguments: String,
}

/// Per-stream state for adapters whose wire format splits one logical value
/// across frames.
///
/// [`PlatformAdapter::read`] is stateless because adapters are shared
/// singletons. An adapter that must remember fragments between frames (Anthropic
/// `input_json_delta`) overrides [`PlatformAdapter::read_stream`] and keeps its
/// state here. The caller creates one instance per stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StreamState {
    /// Tool-call blocks being assembled, in the order they were announced.
    pub tool_blocks: Vec<ToolBlock>,
}

/// One built-in adapter implementation.
/// A request an adapter needs answered before it can build the chat request.
///
/// Several platforms have no one-shot endpoint: a conversation must be created
/// first (`conversationId`, `chat_id`, `session_id`). The host performs this
/// request so the same network policy, timeout and credential handling apply as
/// to the chat call itself; the adapter only declares what to send and where to
/// find the id in the reply.
/// Which part of a compound login credential to place in a query parameter.
///
/// An enum, not a string: a platform that needs a credential value in a query
/// names *which* field it needs, and the host looks it up in a fixed way. A free
/// template would let a manifest interpolate arbitrary credential bytes into any
/// URL, which would weaken the "a manifest cannot redirect a credential" rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialField {
    /// The whole credential string (a single token).
    Raw,
    /// One field of a `key=value; ...` cookie or a JSON credential object.
    Named(&'static str),
}

/// A credential value that must be added to a preparation request's query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryCredential {
    pub query_name: &'static str,
    pub field: CredentialField,
}

/// A project-id discovery a platform requires before it will accept a chat call.
///
/// Some subscription APIs (Cloud Code / Antigravity) key every request to a GCP
/// project that is not known at configuration time. The credential carries an
/// OAuth token; the project is discovered from a control-plane endpoint, sometimes
/// via an onboarding call. The host performs these hops so the same network
/// policy, timeouts and credential handling apply as to the chat request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectProbe {
    /// Which field of a compound credential holds the OAuth access token.
    pub token_field: CredentialField,
    /// Which field of the same credential may already hold the project id.
    /// When present and non-empty, no control-plane call is made.
    pub project_field: CredentialField,
    /// First endpoint: asks the platform which project this account uses.
    pub load_path: &'static str,
    /// Second endpoint, used only when the first returns no project: onboarding.
    pub onboard_path: &'static str,
    /// JSON paths (dotted) checked in order for the project on either reply.
    pub project_paths: &'static [&'static str],
    /// JSON path to the onboarding tier id; a fixed default is used if absent.
    pub tier_path: &'static str,
    /// Official-client user agent the platform expects on these calls.
    pub user_agent: &'static str,
}

/// How the preparation request is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareMethod {
    /// JSON body, the common case.
    Post,
    /// No body. Some platforms hand out a bootstrap token on a GET page.
    Get,
}

/// Where the id comes from in the preparation reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractRule {
    /// Dotted JSON path, e.g. `data.id`.
    Json,
    /// `<meta id="NAME" content="...">` in an HTML document.
    HtmlMeta(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrepareRequest {
    /// Path appended to the source's base URL.
    pub path: String,
    /// Fixed query string, without the leading `?`. Only used when the platform
    /// requires literal protocol parameters; values are declared by the adapter,
    /// never taken from a request, so this cannot redirect a credential.
    pub query: Option<String>,
    /// Credential value to append as one query parameter, when the platform puts
    /// part of the login state in the URL rather than in a header or body.
    pub query_credential: Option<QueryCredential>,
    /// Request body. Fixed values come from the manifest; no message content.
    pub body: Value,
    /// Header name carrying the newly created id in the *next* request.
    pub id_header: String,
    /// JSON path in the response holding that id, e.g. `data.id`.
    pub id_path: String,
    /// Optional project-id discovery performed before the chat body is built.
    /// The discovered value is added to the prepared object under `project`.
    pub probe: Option<ProjectProbe>,
    /// When true, the id is substituted into `{id}` in the chat path instead of
    /// being sent as a header. Some platforms address a conversation by URL.
    pub id_in_path: bool,
    /// Request method; `Post` unless the platform's bootstrap is a GET.
    pub method: PrepareMethod,
    /// How to read the id: a JSON path (default) or an HTML `<meta>` tag.
    pub extract: ExtractRule,
}

/// How a platform serves its model catalogue.
///
/// The shape of a catalogue differs per platform in ways a single generic GET
/// cannot express: the path, whether it needs a signed request, whether a second
/// call is needed for enterprise accounts, and how the ids are nested in the
/// reply. Rather than teach every caller about each platform, the adapter answers
/// with one of these descriptions and the relay executes it.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelCatalogRequest {
    /// Relative path appended to the source's base URL. May contain `{id}`, which
    /// the relay substitutes with the value read from `identity_path`.
    pub path: &'static str,
    /// Query string, without the leading `?`. Literal protocol parameters only.
    pub query: &'static str,
    /// A body sent with the GET, in platforms that sign the body and require the
    /// server to receive exactly what was signed. `None` is the normal case; Qoder's
    /// model catalogue is the exception (it sends `qoder_encode("{}")`).
    pub body: Option<CatalogBody>,
    /// Headers the platform requires on the catalogue call. Values are fixed
    /// protocol facts (an accept type, a client user agent), never a credential:
    /// the profile already places the credential, and duplicating it here would
    /// put a second copy of the secret into a header the vault path never saw.
    pub headers: &'static [(&'static str, &'static str)],
    /// A hop that must run first, because the signature covers a value only that
    /// reply carries (Qoder signs with the account's uid).
    pub identity: Option<CatalogIdentity>,
    /// How to read the model ids out of the reply.
    pub shape: CatalogShape,
    /// This platform's entries carry the model name under a key other than `id`
    /// (a display name, an alias, an upstream key), so a missing `id` is normal
    /// rather than a malformed reply. Declared here because the adapter is the only
    /// thing that knows its own catalogue's conventions.
    pub tolerant: bool,
}

/// The body a catalogue GET must carry, and how to build it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogBody {
    /// Qoder's custom Base64 of the literal `{}`; its signature covers these bytes.
    QoderEmptyJson,
}

/// The identity hop a signed catalogue call needs.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogIdentity {
    /// Path of the identity call. Normally relative to the source's base URL, but
    /// a platform may serve it from a different host — Qoder's userinfo lives on
    /// `openapi.qoder.sh` while chat and the catalogue live on `api1.qoder.sh`.
    pub path: &'static str,
    /// An optional host override, with scheme and host only. The host is still
    /// checked by the same SSRF guard as the source's own base URL; it is a
    /// compiled-in protocol fact, never taken from a request or a manifest.
    pub host: Option<&'static str>,
    /// JSON paths to the value the signature covers, tried in order.
    ///
    /// Qoder's userinfo returns the account id as `id`, while its login response
    /// calls the same value `user_id`; older builds exposed `uid`. Trying all three
    /// in order keeps the identity stable across those shapes.
    pub value_paths: &'static [&'static str],
}

/// Where the ids live in a catalogue reply.
///
/// This is the transport-side copy of the plugin contract's enum: the relay must
/// not depend on the plugin crates, so the two are kept in step by hand and by a
/// test that reads one through the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CatalogShape {
    /// `data[].id` — the OpenAI shape.
    #[default]
    OpenAiData,
    /// `data.models[].id`, chat-capable entries only.
    WorkBuddyModels,
    /// `data[]`, each with `id`.
    EnterpriseArray,
    /// `chat[]` with `key` + `display_name`; the id is the display name with
    /// whitespace removed.
    QoderChat,
    /// `data.categories[].models[]`, where `name` is the id.
    RaccoonCatalog,
}

pub trait PlatformAdapter: Send + Sync {
    /// Stable id a manifest refers to.
    fn id(&self) -> &'static str;

    /// Response media types this adapter can read, in addition to SSE.
    /// Most adapters answer `text/event-stream`. A platform using NDJSON
    /// declares `application/x-ndjson` here; the host then allows that content
    /// type. This lives on the adapter, not in the manifest, so a source cannot
    /// silently change how its responses are decoded.
    fn extra_content_types(&self) -> &'static [&'static str] {
        &[]
    }

    /// Whether the response is newline-delimited JSON instead of SSE.
    /// Each non-empty line is one JSON value handed straight to the adapter.
    fn is_ndjson(&self) -> bool {
        false
    }

    /// Whether this platform's wire format can carry an image part.
    ///
    /// Defaults to `false`, which is the honest answer for every adapter that
    /// rebuilds the body from text: it would drop the image, and the caller
    /// would get an answer to a different question. Such a request is refused
    /// *before* it leaves, with `image_not_supported_by_platform`, instead of
    /// letting the upstream answer 400 about a field it never saw.
    fn accepts_images(&self) -> bool {
        false
    }

    /// Turn a wire chunk into SSE-framed bytes before the host decodes it.
    ///
    /// Most platforms already speak SSE and use the identity transform. A binary
    /// framing (AWS Event Stream) is translated into `data: {json}\n\n` blocks so
    /// the rest of the pipeline — including the truncation and terminal-signal
    /// rules — stays identical for every platform. The adapter owns a small
    /// buffer because a frame can span several HTTP chunks.
    fn transform_chunk(&self, chunk: &[u8], _buffer: &mut Vec<u8>) -> Result<Vec<u8>, String> {
        Ok(chunk.to_vec())
    }

    /// Called at end-of-body to flush or validate buffered wire bytes.
    /// A binary framer rejects a partial frame here instead of presenting a
    /// truncated answer as complete.
    fn transform_finish(&self, _buffer: &mut Vec<u8>) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }

    /// Whether a clean end-of-body is itself the terminal signal for this wire
    /// format. AWS Event Stream has no `[DONE]` sentinel and no finish frame;
    /// the stream ending is the platform's completion. Such a format must still
    /// have produced at least one real frame — an empty body stays a failure.
    fn eof_completes_stream(&self) -> bool {
        false
    }

    /// Whether this platform is a task: one request starts work, and the result
    /// must be polled. Task adapters do not use stream framing at all.
    fn is_task(&self) -> bool {
        false
    }

    /// Where to POST the task. Only used when `is_task()`.
    fn task_start_path(&self) -> &'static str {
        ""
    }

    /// Where to GET the task status, with `{id}` replaced by the session id.
    fn task_poll_path(&self) -> &'static str {
        ""
    }

    /// Extract the task id from the POST reply.
    fn task_id(&self, reply: &Value) -> Option<String> {
        reply
            .get("session_id")
            .or_else(|| reply.get("sessionId"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
    }

    /// Whether polling should stop. `true` for both success and terminal
    /// failure; `reply` is used to tell them apart.
    fn task_finished(&self, reply: &Value) -> bool {
        let status = reply
            .get("status_enum")
            .or_else(|| reply.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("");
        matches!(
            status,
            "finished" | "blocked" | "expired" | "stopped" | "error" | "failed"
        )
    }

    /// The assistant reply from a finished task. Empty means the task failed.
    fn task_reply(&self, reply: &Value) -> Option<String> {
        let messages = reply.get("messages")?.as_array()?;
        for message in messages.iter().rev() {
            if message.get("type").and_then(Value::as_str) == Some("devin_message") {
                if let Some(text) = message.get("message").and_then(Value::as_str) {
                    if !text.trim().is_empty() {
                        return Some(text.to_owned());
                    }
                }
            }
        }
        None
    }

    /// How long to wait between polls, in seconds.
    fn task_poll_secs(&self) -> u64 {
        3
    }

    /// How long to poll before giving up, in seconds.
    fn task_timeout_secs(&self) -> u64 {
        300
    }

    /// Build the upstream request body from a canonical request.
    ///
    /// The adapter may restructure freely — that is the point — but it must not
    /// invent message content: only the caller decides what the user said.
    ///
    /// The `secret` argument is passed in rather than read by the adapter:
    /// some platforms put the credential *inside the body* instead of a header.
    /// The host resolves it from the vault, so the same checks apply either way;
    /// an adapter that fetched it itself would bypass them.
    fn build(
        &self,
        request: &CanonicalRequest,
        secret: Option<&str>,
        prepared: Option<&Value>,
    ) -> Result<Value, String>;

    /// A request that must succeed before the chat request can be built.
    ///
    /// `None` for platforms with a one-shot endpoint, which is the common case.
    /// The host executes it and passes the returned id back to [`Self::build`].
    fn prepare(&self, _request: &CanonicalRequest) -> Option<PrepareRequest> {
        None
    }

    /// Where this platform publishes its model catalogue, when this build knows.
    ///
    /// The generic path (`GET {base_url}/{models_path}`, reading `data[].id`) fits
    /// OpenAI-shaped endpoints only. Several supported platforms answer a different
    /// shape at a different path, so they say so here.
    ///
    /// `None` is **not** a claim that the platform has no catalogue; it means this
    /// build has no implementation for it. The sync handler then keeps the generic
    /// path instead of refusing: a wrong path costs one readable 404, while a
    /// refusal would assert something about the platform that was never checked.
    ///
    /// Returning `Some` makes this authoritative — only the ids produced are
    /// stored, so the adapter also owns filtering, because a raw catalogue
    /// routinely carries embedding and image models that cannot serve a chat call.
    fn model_catalog(&self) -> Option<ModelCatalogRequest> {
        None
    }

    /// Read one decoded SSE data frame.
    ///
    /// Returning `None` means the frame carried no assistant output (a heartbeat,
    /// a status update, an empty snapshot). An `Err` means the frame contradicts
    /// the protocol and the stream must not be presented as complete.
    fn read(&self, frame: &Value) -> Result<Option<Frame>, String>;

    /// Read one decoded SSE data frame with per-stream state.
    ///
    /// Adapters whose frames carry fragments of one value across several events
    /// (Anthropic `input_json_delta` for tool arguments) override this and use
    /// `state` to remember what earlier frames announced. The default is the
    /// stateless [`Self::read`], so adapters that report whole values are
    /// unaffected. The caller creates one [`StreamState`] per stream and passes
    /// the same instance for every frame of that stream.
    fn read_stream(
        &self,
        frame: &Value,
        _state: &mut StreamState,
    ) -> Result<Option<Frame>, String> {
        self.read(frame)
    }

    /// Query parameters the platform requires on the chat URL.
    ///
    /// Some web clients put derived client identity (a device id, a protocol
    /// version) in the query string. Values are produced by the adapter from the
    /// credential, never from the caller's request, and the host appends them
    /// through `Url` so no value can inject an extra parameter or fragment.
    fn query(&self, _request: &CanonicalRequest, _secret: Option<&str>) -> Vec<(String, String)> {
        Vec::new()
    }

    /// Headers this adapter must add to the outbound request.
    ///
    /// Exists because some platforms sign with a header *group* rather than a
    /// query parameter (a signature plus its nonce and timestamp), which the
    /// declarative signing scheme cannot express — it places one value. Returning
    /// them here keeps the whole protocol, including how it authenticates, inside
    /// the adapter that knows the platform.
    ///
    /// Values must not be the account credential: that is the profile's job, and
    /// an adapter that read the secret directly would bypass the vault path.
    fn headers(&self, request: &CanonicalRequest, secret: Option<&str>) -> Vec<(String, String)> {
        let _ = (request, secret);
        Vec::new()
    }

    /// Assemble the final completion content once the stream ends.
    ///
    /// `text` is the accumulated assistant text (already resolved from snapshots
    /// or deltas by the caller), `tool_calls` the merged calls, and
    /// `finish_reason` the last non-empty reason seen. Defaults to a plain text
    /// answer, which is right for most adapters.
    fn pack(&self, text: &str, tool_calls: Vec<Value>, finish_reason: Option<String>) -> Value {
        let message = if tool_calls.is_empty() {
            serde_json::json!({"role": "assistant", "content": text})
        } else {
            serde_json::json!({
                "role": "assistant",
                "content": if text.is_empty() { Value::Null } else { Value::String(text.to_owned()) },
                "tool_calls": tool_calls,
            })
        };
        serde_json::json!({
            "message": message,
            "finish_reason": finish_reason.unwrap_or_else(|| "stop".into()),
        })
    }
}

/// Built-in adapters, by id.
///
/// Registration is explicit rather than discovered: this binary ships exactly the
/// adapters listed here, and a manifest naming anything else is reported as
/// unavailable. Discovery would make the set of runnable protocols depend on
/// build-time scanning, which is harder to reason about than a list.
pub fn builtin(id: &str) -> Option<&'static dyn PlatformAdapter> {
    let adapters: &[&'static dyn PlatformAdapter] = &[
        &crate::adapters::accio::Accio,
        &crate::adapters::anthropic::Anthropic,
        &crate::adapters::autoclaw::AutoClaw,
        &crate::adapters::coze::Coze,
        &crate::adapters::metaso::Metaso,
        &crate::adapters::mimo::Mimo,
        &crate::adapters::monkeycode::MonkeyCode,
        &crate::adapters::qoder::Qoder,
        &crate::adapters::qwen::Qwen,
        &crate::adapters::opencode::OpenCode,
        &crate::adapters::orcaterm::Orcaterm,
        &crate::adapters::glm::Glm,
        &crate::adapters::trae::Trae,
        &crate::adapters::commandcode::CommandCode,
        &crate::adapters::devin::Devin,
        &crate::adapters::deepseek::DeepSeek,
        &crate::adapters::doubao::Doubao,
        &crate::adapters::yuanbao::Yuanbao,
        &crate::adapters::cloudcode::CloudCode,
        &crate::adapters::kiro::Kiro,
        &crate::adapters::kuku::Kuku,
    ];
    adapters.iter().find(|adapter| adapter.id() == id).copied()
}

/// Ids this build implements, for diagnostics and for the console to show which
/// values a manifest may use.
pub fn builtin_ids() -> Vec<&'static str> {
    vec![
        crate::adapters::accio::Accio.id(),
        crate::adapters::anthropic::Anthropic.id(),
        crate::adapters::autoclaw::AutoClaw.id(),
        crate::adapters::coze::Coze.id(),
        crate::adapters::metaso::Metaso.id(),
        crate::adapters::mimo::Mimo.id(),
        crate::adapters::monkeycode::MonkeyCode.id(),
        crate::adapters::qoder::Qoder.id(),
        crate::adapters::qwen::Qwen.id(),
        crate::adapters::opencode::OpenCode.id(),
        crate::adapters::orcaterm::Orcaterm.id(),
        crate::adapters::glm::Glm.id(),
        crate::adapters::trae::Trae.id(),
        crate::adapters::commandcode::CommandCode.id(),
        crate::adapters::devin::Devin.id(),
        crate::adapters::deepseek::DeepSeek.id(),
        crate::adapters::doubao::Doubao.id(),
        crate::adapters::yuanbao::Yuanbao.id(),
        crate::adapters::cloudcode::CloudCode.id(),
        crate::adapters::kiro::Kiro.id(),
        crate::adapters::kuku::Kuku.id(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_id_is_not_resolved() {
        // A manifest naming an adapter this build does not ship must be reported,
        // not silently treated as passthrough: the request would otherwise go out
        // in the wrong protocol and fail with an opaque upstream error.
        assert!(builtin("no-such-adapter").is_none());
        assert!(builtin("").is_none());
    }

    #[test]
    fn the_registered_adapters_are_findable_by_their_own_ids() {
        for id in builtin_ids() {
            let adapter =
                builtin(id).unwrap_or_else(|| panic!("{id} is listed but not registered"));
            assert_eq!(adapter.id(), id);
        }
    }
}
