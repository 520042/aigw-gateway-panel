//! OpenAI text-chat transport for administrator-configured sources.
//!
//! Incoming HTTP headers/targets are deliberately not part of this API. `secret`
//! must come from credential storage, never from a caller's Authorization header.
//! Successful chat bodies stay streaming: the caller must bound JSON collection,
//! inspect JSON/chunks with [`inspect_chat_json`], and require an actual `[DONE]`
//! for SSE completion. Function tools are transported, never executed; vision and
//! Responses are unsupported.

pub mod adapters;
mod security;
pub mod signing;
mod sse;

pub use adapters::CatalogShape;
pub use sse::{SseDecoder, MAX_SSE_FRAME_BYTES};

use gateway_contracts::SourceInput;
use gateway_domain::{AuthKind, CanonicalRequest, Source, Usage};
use reqwest::{header, Client, RequestBuilder, Response};
use serde_json::Value;
use std::{fmt, time::Duration};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
const MODELS_TIMEOUT: Duration = Duration::from_secs(20);
const ERROR_BODY_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_MODELS_BYTES: usize = 1024 * 1024;
const MAX_ERROR_BYTES: usize = 64 * 1024;
/// A pasted cookie transcript is bounded: real ones are a few kilobytes, and an
/// unbounded header would be rejected by the upstream anyway.
pub const MAX_COOKIE_BYTES: usize = 32 * 1024;
pub const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TOOL_DEFINITIONS: usize = 128;
pub const MAX_TOOL_CALLS: usize = 128;
pub const MAX_TOOL_SCHEMA_BYTES: usize = 64 * 1024;
pub const MAX_TOOL_ARGUMENT_BYTES: usize = 64 * 1024;
const MAX_MODELS: usize = 4096;

/// A stable, safe error description. No upstream body, URL or credential is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayError {
    pub code: String,
    pub status: u16,
    pub retryable: bool,
}

/// The facts a Qoder-family sign-in resolved for one account: its own hosts (an
/// enterprise instance is not the public site), the uid the signature covers, and
/// the device token identity is read with. The control plane fills this from the
/// stored credential; the relay never reads the vault itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QoderAccount {
    pub chat_host: Option<String>,
    pub identity_host: Option<String>,
    pub uid: Option<String>,
    pub device_token: Option<String>,
    /// Identity path on the openapi host, when the site declares one (QwenWork).
    pub userinfo_path: Option<String>,
}

/// How to address and authenticate one upstream.
///
/// One catalogue entry: the routing id plus the platform's raw object.
///
/// `id` is the only value the relay routes on. `raw` is kept so the control
/// plane can show owned_by/context/modalities without teaching the relay each
/// platform's metadata vocabulary.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogModel {
    pub id: String,
    pub raw: Value,
}

/// This is the transport view of a plugin's protocol profile. It intentionally
/// mirrors only the parts the relay acts on, so the transport crate does not
/// depend on the plugin crates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportProfile {
    pub chat_path: String,
    pub models_path: String,
    /// How model ids are nested in the catalogue reply. Declared by the plugin,
    /// because the nesting is a platform fact the generic OpenAI reader cannot
    /// guess — and guessing wrong stores an empty list instead of reporting it.
    pub models_shape: CatalogShape,
    /// Host of the signed identity hop, when it differs from `base_url`.
    pub models_identity_host: Option<String>,
    /// This platform's catalogue names its models by display name or alias rather
    /// than by `id`, so a missing `id` is normal and must not fail the sync.
    ///
    /// Exists because Agent2API keeps a 14-platform exemption list for exactly this
    /// (an id-only gate rejects legitimate catalogues there). Expressed as a
    /// per-provider flag instead of a hardcoded list: the list lives in a manifest,
    /// where an operator can see it, rather than in this crate's source.
    pub models_tolerant: bool,
    pub auth: AuthPlacement,
    pub api_version_header: Option<String>,
    pub api_version: Option<String>,
    /// Renames/relocations applied to the outbound request body only.
    pub request_fields: RequestFieldMap,
    /// Headers the upstream requires on every request, from the manifest.
    pub fixed_headers: std::collections::BTreeMap<String, String>,
    /// How the request is signed, when the upstream wants a computed signature.
    pub signing: Option<signing::SigningScheme>,
    /// Id of the built-in adapter translating this platform's protocol.
    ///
    /// Stored as an id rather than a trait object so the profile stays `Debug`,
    /// `Clone` and comparable — it is read on every request and appears in logs.
    /// Resolution happens at the point of use, and an unresolvable id is an error
    /// there rather than a silent passthrough.
    pub adapter: Option<&'static str>,
    /// Whether this platform's remote agent may be told to proceed without the
    /// caller deciding.
    ///
    /// Host policy, not manifest policy: descriptors that set it are refused at
    /// load, and the control plane passes a hardcoded `false`. The field remains
    /// so a future server-level switch has a place to land; no plugin can turn it
    /// on.
    pub auto_approve_remote_actions: bool,
    /// The `service_tier` body field the upstream receives (magpie's
    /// `Group.Fast` / `Group.Ultra`): `priority` for Fast, `ultrafast` for
    /// Ultrafast, `None` for Standard (the field is left out). Set per member
    /// by the control plane; a plugin manifest cannot set it.
    pub service_tier: Option<&'static str>,
}

/// Upstream names for canonical request fields, plus constant additions.
///
/// The control plane owns non-streaming response decoding, independently of
/// these outbound names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestFieldMap {
    pub model: Option<String>,
    pub messages: Option<String>,
    pub stream: Option<String>,
    pub max_tokens: Option<String>,
    pub temperature: Option<String>,
    pub tools: Option<String>,
    pub tool_choice: Option<String>,
    pub fixed: std::collections::BTreeMap<String, String>,
}

/// Where the credential goes on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthPlacement {
    Bearer,
    Header(String),
    /// A pasted browser cookie transcript, sent as the `Cookie` header.
    Cookie,
    /// `Authorization: Basic base64(key:secret)`.
    Basic,
    None,
}

impl Default for TransportProfile {
    fn default() -> Self {
        Self {
            chat_path: "chat/completions".into(),
            models_path: "models".into(),
            models_shape: CatalogShape::OpenAiData,
            models_identity_host: None,
            models_tolerant: false,
            auth: AuthPlacement::Bearer,
            api_version_header: None,
            api_version: None,
            request_fields: RequestFieldMap::default(),
            fixed_headers: std::collections::BTreeMap::new(),
            signing: None,
            adapter: None,
            auto_approve_remote_actions: false,
            service_tier: None,
        }
    }
}

impl RelayError {
    fn new(code: &'static str, status: u16, retryable: bool) -> Self {
        Self {
            code: code.into(),
            status,
            retryable,
        }
    }

    fn invalid_response() -> Self {
        Self::new("upstream_invalid_response", 502, false)
    }

    fn invalid_request() -> Self {
        Self::new("invalid_plugin_profile", 500, false)
    }

    fn from_transport(error: reqwest::Error) -> Self {
        // Preserve our DNS policy failures without exposing reqwest's URL-bearing
        // Display string. All other errors are reduced to fixed public codes.
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            if let Some(relay) = cause.downcast_ref::<Self>() {
                return relay.clone();
            }
            source = cause.source();
        }
        if error.is_timeout() {
            Self::new("upstream_timeout", 504, true)
        } else if error.is_connect() {
            Self::new("upstream_connection_failed", 502, true)
        } else {
            Self::new("upstream_transport_error", 502, true)
        }
    }
}

impl fmt::Display for RelayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("relay request failed")
    }
}

impl std::error::Error for RelayError {}

/// Validate syntax and literal addresses without performing a network lookup.
/// DNS names are rechecked by the guarded resolver at each new connection.
/// `allow_private` is an administrator-only setting, not a request parameter.
/// An API prefix such as `https://example.com/v1/` is accepted as-is; `/v1`
/// is never added automatically. URL credentials, query strings and fragments
/// (including empty ones) are rejected rather than silently removed.
pub fn validate_source(input: &SourceInput) -> Result<(), RelayError> {
    security::base_url(&input.base_url, input.allow_private)?;
    if input.auth_kind == AuthKind::Bearer {
        if let Some(secret) = input.secret.as_deref().filter(|s| !s.is_empty()) {
            // The placement is decided by the source's plugin, which this
            // function does not know. So it must not assume a bearer token: a
            // cookie transcript legitimately contains spaces and semicolons and
            // would be refused here for no reason. What is enforced at write
            // time is what applies to every placement — bounded, no control
            // bytes — and the placement-specific rule runs when the credential
            // is actually attached.
            validate_secret_text(secret)?;
        }
    }
    Ok(())
}

/// Placement-independent secret checks.
///
/// A credential of any kind must be non-empty, bounded, and free of control
/// bytes: a line break inside a header value would split it and let the rest be
/// read as additional headers. Everything beyond this depends on where the
/// secret is sent, so it is checked at that point instead.
fn validate_secret_text(secret: &str) -> Result<(), RelayError> {
    if secret.is_empty()
        || secret.len() > MAX_COOKIE_BYTES
        || secret.bytes().any(|b| b == 13 || b == 10 || b == 0)
    {
        return Err(RelayError::new("source_secret_invalid", 400, false));
    }
    Ok(())
}

/// Separate client pools prevent private-address permissions from crossing
/// source policies. Both clients disable proxies, redirects and request retries.
#[derive(Clone)]
pub struct OpenAiRelay {
    public_client: Client,
    private_client: Client,
}

impl OpenAiRelay {
    pub fn new() -> Result<Self, RelayError> {
        Ok(Self {
            public_client: build_client(false)?,
            private_client: build_client(true)?,
        })
    }

    pub fn validate_source(input: &SourceInput) -> Result<(), RelayError> {
        validate_source(input)
    }

    fn client(&self, source: &Source) -> &Client {
        if source.allow_private {
            &self.private_client
        } else {
            &self.public_client
        }
    }

    /// Fetch and validate a bounded OpenAI `/models` response.
    pub async fn models(
        &self,
        source: &Source,
        secret: Option<&str>,
    ) -> Result<Vec<String>, RelayError> {
        self.models_with_profile(source, secret, &TransportProfile::default())
            .await
    }

    /// Same as [`Self::models`], addressed by a plugin's protocol profile.
    pub async fn models_with_profile(
        &self,
        source: &Source,
        secret: Option<&str>,
        profile: &TransportProfile,
    ) -> Result<Vec<String>, RelayError> {
        Ok(self
            .models_detailed_with_profile(source, secret, profile)
            .await?
            .into_iter()
            .map(|model| model.id)
            .collect())
    }

    /// Catalogue entries with the platform's own fields preserved.
    ///
    /// The id is still the only routing key; `raw` is evidence for display and
    /// metadata (owned_by, context window, modalities) and is never used to pick
    /// a destination.
    pub async fn models_detailed_with_profile(
        &self,
        source: &Source,
        secret: Option<&str>,
        profile: &TransportProfile,
    ) -> Result<Vec<CatalogModel>, RelayError> {
        // An adapter that declares a catalogue owns the whole call: its path, its
        // signing, and how to read the reply. Everything below is the generic path
        // for OpenAI-shaped endpoints.
        if let Some(adapter) = profile.adapter.and_then(adapters::builtin) {
            if let Some(catalog) = adapter.model_catalog() {
                return self
                    .adapter_catalog(source, secret, profile, adapter, &catalog)
                    .await;
            }
        }
        validate_profile(profile)?;
        let url = security::endpoint_with_path(source, &profile.models_path)?;
        let (url, signed) = self.sign_url(source, profile, url, "GET", String::new(), secret)?;
        let request = authenticate_with(
            self.client(source).get(url),
            source.auth_kind,
            secret,
            profile,
        )?
        .header(header::ACCEPT, "application/json")
        .timeout(MODELS_TIMEOUT);
        let request = apply_fixed_headers(request, profile, secret, None)?;
        let request = apply_signature(request, signed)?;
        let response =
            check_status(request.send().await.map_err(RelayError::from_transport)?).await?;
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
        inspect_error(&value)?;
        // The manifest names the shape; `models_tolerant` is its statement that this
        // platform's ids are display names rather than ids.
        let models = catalog_models(&value, profile.models_shape, profile.models_tolerant)?;
        if models.len() > MAX_MODELS {
            return Err(RelayError::new("upstream_response_too_large", 502, false));
        }
        Ok(models)
    }

    /// Run a catalogue call the adapter described.
    ///
    /// The adapter supplies the path and the shape; the host still owns the
    /// destination (derived from the source's own `base_url`), the credential
    /// placement, and the response bound. That split is deliberate: an adapter
    /// knows its platform's protocol, but must not be able to send a stored
    /// credential anywhere the operator did not configure.
    async fn adapter_catalog(
        &self,
        source: &Source,
        secret: Option<&str>,
        profile: &TransportProfile,
        adapter: &'static dyn adapters::PlatformAdapter,
        catalog: &adapters::ModelCatalogRequest,
    ) -> Result<Vec<CatalogModel>, RelayError> {
        // A signed catalogue covers a value only the identity hop returns (Qoder
        // signs with the account's uid). The hop runs first and its value is used
        // as the signing input; without it the signature would be rejected as a
        // credential failure, which is exactly the confusion this ordering avoids.
        let identity = match &catalog.identity {
            None => None,
            Some(identity) => {
                // A platform can serve identity from a different host (Qoder:
                // openapi.qoder.sh for userinfo, api1.qoder.sh for chat). Build a
                // throwaway source with the override host so the SAME SSRF guard
                // checks it — an override is a protocol constant, but it must not
                // become a hole around base_url validation.
                let host = profile.models_identity_host.as_deref().or(identity.host);
                let hop_source = match host {
                    Some(host) => {
                        let mut clone = source.clone();
                        clone.base_url = host.to_owned();
                        clone
                    }
                    None => source.clone(),
                };
                let url = security::endpoint_with_path(&hop_source, identity.path)?;
                let mut request = authenticate_with(
                    self.client(source).get(url),
                    source.auth_kind,
                    secret,
                    profile,
                )?;
                // A signed identity hop may need a bearer token even when the chat
                // profile places the credential elsewhere. Qoder's userinfo is
                // called with `Authorization: Bearer <accessToken>` in every
                // reference implementation, while its chat endpoint relies on the
                // COSY header group (hence `auth_placement = "none"`). Adding it
                // here keeps the two hops distinct without weakening the profile.
                if host.is_some() {
                    if let Some(token) = secret.filter(|value| !value.is_empty()) {
                        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
                    }
                }
                let request = request
                    .header(header::ACCEPT, "application/json")
                    .timeout(MODELS_TIMEOUT);
                let response =
                    check_status(request.send().await.map_err(RelayError::from_transport)?).await?;
                let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
                let value: Value =
                    serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
                inspect_error(&value)?;
                Some(
                    identity
                        .value_paths
                        .iter()
                        .find_map(|path| json_path(&value, path))
                        .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?,
                )
            }
        };

        let mut url = security::endpoint_with_path(source, catalog.path)?;
        if !catalog.query.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(url::form_urlencoded::parse(catalog.query.as_bytes()).into_owned());
        }
        // Qoder signs the exact bytes it sends, including on a GET catalogue.
        // Building them once here and using them for both the signature and the
        // request keeps the two in step — the reference rejects a body that differs
        // from the one the signature covered.
        let catalog_body: Option<String> = catalog
            .body
            .map(|adapters::CatalogBody::QoderEmptyJson| adapters::qoder_cosy::qoder_encode(b"{}"));
        let mut request = self
            .client(source)
            .get(url.clone())
            .header(header::ACCEPT, "application/json")
            .timeout(MODELS_TIMEOUT);
        if let Some(body) = &catalog_body {
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.clone());
        }
        // The adapter's own headers are protocol constants; a cookie-carrying
        // platform still needs its credential placed by the profile, so both
        // sets are applied and the credential one is never overridden.
        for (name, value) in catalog.headers {
            request = request.header(*name, *value);
        }
        let request = authenticate_with(request, source.auth_kind, secret, profile)?;
        // Qoder: the signature covers the full URL and the request body, and the
        // body for a GET catalogue is empty. The signing scheme lives in the
        // adapter's COSY session, which is why a generic signing block cannot
        // express it. The host asks the adapter for the header group instead.
        let request = match (identity.as_deref(), adapter_id_is(adapter, "qoder")) {
            (Some(uid), true) => {
                let token = secret
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| RelayError::new("source_secret_missing", 503, false))?;
                let session = adapters::qoder_cosy::CosySession::new(uid, token)
                    .map_err(|_| RelayError::new("upstream_protocol_unsupported", 400, false))?;
                let mut signed = request;
                let body = catalog_body.as_deref().unwrap_or("");
                for (name, value) in session.headers(body, url.as_str(), "") {
                    signed = signed.header(name, value);
                }
                signed
            }
            _ => request,
        };
        let response =
            check_status(request.send().await.map_err(RelayError::from_transport)?).await?;
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
        inspect_error(&value)?;
        // An adapter describes its own catalogue, so it also knows whether the ids
        // in it are ids or display names. It gets the same escape hatch the manifest
        // path has, rather than being forced through the strict reader.
        let models = catalog_models(&value, catalog.shape, catalog.tolerant)?;
        if models.len() > MAX_MODELS {
            return Err(RelayError::new("upstream_response_too_large", 502, false));
        }
        Ok(models)
    }

    /// Forward every field in the canonical text-chat request, without rewriting
    /// the model, roles, sampling parameters, or stream flag. Unsupported fields
    /// must already have failed the domain's deny_unknown_fields deserialization.
    /// HTTP errors are sanitized here; 200 JSON errors are inspected by the caller.
    pub async fn send(
        &self,
        source: &Source,
        request: &CanonicalRequest,
        secret: Option<&str>,
    ) -> Result<Response, RelayError> {
        self.send_with_profile(source, request, secret, &TransportProfile::default())
            .await
    }

    /// Same as [`Self::send`], addressed by a plugin's protocol profile.
    pub async fn send_with_profile(
        &self,
        source: &Source,
        request: &CanonicalRequest,
        secret: Option<&str>,
        profile: &TransportProfile,
    ) -> Result<Response, RelayError> {
        self.send_with_profile_and_body(source, request, secret, profile, |_| {})
            .await
    }

    /// Same as [`Self::send_with_profile`], with a hook that may modify the
    /// outbound JSON body before it leaves.
    ///
    /// The hook runs after the profile's field mapping, so a source that needs a
    /// field removed or renamed (an upstream rejecting `tools`, say) is handled
    /// per source without every other source changing. It must not be used to
    /// rewrite message content: that changes what the caller asked for.
    pub async fn send_with_profile_and_body<F>(
        &self,
        source: &Source,
        request: &CanonicalRequest,
        secret: Option<&str>,
        profile: &TransportProfile,
        adjust: F,
    ) -> Result<Response, RelayError>
    where
        F: FnOnce(&mut serde_json::Map<String, serde_json::Value>),
    {
        validate_request(request)?;
        validate_profile(profile)?;
        // An adapter may need a session id before it can build the chat body.
        // The host performs that request so the network policy and credential
        // handling are identical to the chat call, then hands the reply back.
        let adapter = profile.adapter.and_then(adapters::builtin);
        // An image part that this platform's protocol cannot carry is refused
        // here, before any network call. Letting it through means the adapter
        // rebuilds the body from text, the picture disappears, and the caller
        // gets an answer to a different question — or a passthrough source gets
        // an upstream 400 about a field it never received.
        if adapter.is_some_and(|adapter| !adapter.accepts_images())
            && request
                .messages
                .iter()
                .any(|message| message.content.has_image())
        {
            return Err(RelayError::new(
                "image_not_supported_by_platform",
                400,
                false,
            ));
        }
        let prepared = match adapter.and_then(|adapter| adapter.prepare(request)) {
            Some(prepare) => Some(
                run_prepare(
                    self.client(source),
                    source,
                    secret,
                    profile,
                    &prepare,
                    adapter,
                )
                .await?,
            ),
            None => None,
        };
        // A platform that addresses a conversation by URL has its id substituted
        // into the path *before* parsing: `Url` would percent-encode a literal
        // `{id}`, and the substitution would then never match.
        let chat_path = match prepared
            .as_ref()
            .and_then(|value| value.get("path_id"))
            .and_then(Value::as_str)
        {
            Some(id) if profile.chat_path.contains("{id}") => profile.chat_path.replace("{id}", id),
            _ => profile.chat_path.clone(),
        };
        let mut url = security::endpoint_with_path(source, &chat_path)?;
        // Adapter-declared query parameters (derived client identity). Appended
        // through `Url`, so values cannot introduce extra parameters.
        if let Some(adapter) = adapter {
            let pairs = adapter.query(request, secret);
            if !pairs.is_empty() {
                url.query_pairs_mut().extend_pairs(pairs);
            }
        }
        // An adapter owns the body shape entirely: the platform does not accept an
        // OpenAI request, so applying the field map first and then translating
        // would mean translating something that was already wrong.
        let body = match adapter {
            Some(adapter) => adapter
                .build(request, secret, prepared.as_ref())
                .map_err(|_| RelayError::new("upstream_protocol_unsupported", 400, false))?,
            None => request_body(request, &profile.request_fields)?,
        };
        // `request_body` always builds an object; anything else is a bug in the
        // mapper rather than a caller error.
        let mut object = match body {
            serde_json::Value::Object(object) => object,
            _ => return Err(RelayError::invalid_response()),
        };
        // The member's speed preference (magpie Group.Fast / Group.Ultra).
        // Applied after the adapter's own body shape and before the per-source
        // adjustments, so an adjustment can still remove it for a vendor that
        // rejects the field. Standard means no field at all.
        if let Some(tier) = profile.service_tier {
            object.insert(
                "service_tier".into(),
                serde_json::Value::String(tier.to_owned()),
            );
        }
        // Per-source adjustments still apply: they exist to remove a field a
        // platform rejects, which is orthogonal to the protocol translation.
        adjust(&mut object);
        let body = serde_json::Value::Object(object);
        let (url, signed) =
            self.sign_url(source, profile, url, "POST", body.to_string(), secret)?;
        let outbound = authenticate_with(
            self.client(source).post(url),
            source.auth_kind,
            secret,
            profile,
        )?;
        // Adapter-declared headers (a signature group, for instance) go after the
        // credential so they cannot displace it, and before the manifest's fixed
        // headers so an operator can still override a value.
        // An adapter declares the platform's *exact* Accept header. Qwen requires
        // `application/json` even for a streaming request (aigw2 qwen.rs:113), while
        // a generic OpenAI-compatible source needs `text/event-stream` when the
        // caller asked for a stream. Adding the generic value on top of an adapter's
        // own made reqwest send `application/json, text/event-stream` and gave Qwen a
        // header it does not accept. So the fallback is applied only when no adapter
        // has spoken for this header.
        let mut adapter_set_accept = false;
        let outbound = match profile.adapter {
            Some(id) => match adapters::builtin(id) {
                Some(adapter) => {
                    let mut with_headers = outbound;
                    for (name, value) in adapter.headers(request, secret) {
                        let header_name = header::HeaderName::from_bytes(name.as_bytes())
                            .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
                        if header_name == header::ACCEPT {
                            adapter_set_accept = true;
                        }
                        let mut header_value = header::HeaderValue::from_str(&value)
                            .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
                        header_value.set_sensitive(true);
                        with_headers = with_headers.header(header_name, header_value);
                    }
                    with_headers
                }
                None => return Err(RelayError::new("PLUGIN_RUNTIME_UNSUPPORTED", 503, false)),
            },
            None => outbound,
        };
        let outbound = apply_fixed_headers(outbound, profile, secret, Some(&body))?;
        let outbound = if adapter_set_accept {
            outbound
        } else {
            outbound.header(
                header::ACCEPT,
                if request.stream {
                    "text/event-stream"
                } else {
                    "application/json"
                },
            )
        };
        let outbound = apply_signature(outbound, signed)?;
        let outbound = outbound.json(&body);
        check_status(outbound.send().await.map_err(RelayError::from_transport)?).await
    }

    /// Compute the signature for one request and attach it to the URL.
    ///
    /// Signing happens after the body is final, because the body may be part of
    /// the canonical string. Returning the possibly-augmented URL keeps the query
    /// and header placements in one place instead of threading a mutable request
    /// builder through every caller.
    fn sign_url(
        &self,
        source: &Source,
        profile: &TransportProfile,
        url: url::Url,
        method: &str,
        body: String,
        secret: Option<&str>,
    ) -> Result<(url::Url, Option<signing::Signed>), RelayError> {
        let Some(scheme) = &profile.signing else {
            return Ok((url, None));
        };
        let key = signing_key(scheme, secret)?;
        let path = url.path().to_owned();
        let query = url.query().unwrap_or("").to_owned();
        // Manifest constants first, then `source_id`, so a manifest cannot
        // shadow an identity value the gateway owns.
        let mut vars: Vec<(&str, &str)> = scheme
            .vars
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        vars.push(("source_id", source.id.as_str()));
        let signed = scheme
            .sign(
                &signing::SignInput {
                    method,
                    path: &path,
                    query: &query,
                    body: &body,
                    // Constants from the manifest (an app id, a function name)
                    // plus the source id. Both are non-secret identifiers; the
                    // credential is supplied separately as the signing key.
                    vars,
                    // Wall-clock milliseconds. A platform that signs a timestamp
                    // compares it with its own clock, so this must be real time —
                    // a monotonic counter would fail the signature.
                    timestamp_ms: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|elapsed| elapsed.as_millis() as u64)
                        .unwrap_or(0),
                },
                &key,
            )
            .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
        match &signed.placement {
            signing::Placement::Query { name } => {
                let mut url = url;
                // The constants the signature was computed over must also be
                // sent: a platform verifies by rebuilding the material from the
                // request it received, so omitting them from the query would make
                // the signature unverifiable even though it was computed right.
                {
                    let mut pairs = url.query_pairs_mut();
                    for (key, value) in &scheme.vars {
                        pairs.append_pair(key, value);
                    }
                }
                url.query_pairs_mut().append_pair(name, &signed.signature);
                if let Some(timestamp) = &signed.timestamp {
                    // Named by the scheme, not hard-coded: platforms use `t`,
                    // `_t` and `timestamp` for the same thing.
                    let timestamp_name = match &signed.timestamp_placement {
                        Some(signing::Placement::Query { name }) => name.clone(),
                        _ => "t".to_owned(),
                    };
                    url.query_pairs_mut()
                        .append_pair(&timestamp_name, timestamp);
                }
                Ok((url, None))
            }
            // A header placement is applied to the request builder instead.
            signing::Placement::Header { .. } => Ok((url, Some(signed))),
        }
    }

    /// Run a task-style platform adapter: POST once to start work, then GET the
    /// session until it reaches a terminal state. Polling lives in the host so
    /// credential placement, network policy and timeouts apply to every hop.
    /// A session id is checked as an identifier, never interpolated as a URL.
    pub async fn run_task(
        &self,
        source: &Source,
        request: &CanonicalRequest,
        secret: Option<&str>,
        profile: &TransportProfile,
        adapter: &'static dyn adapters::PlatformAdapter,
    ) -> Result<Value, RelayError> {
        let start_url = security::endpoint_with_path(source, adapter.task_start_path())?;
        let body = adapter
            .build(request, secret, None)
            .map_err(|_| RelayError::new("upstream_protocol_unsupported", 400, false))?;
        // Apply the adapter's own headers first, then fall back to `application/json`
        // only when the adapter did not declare Accept. Setting the generic value
        // *before* the adapter made reqwest send `application/json, application/json`
        // on Devin's session start/poll — a duplicate the platform can reject.
        let mut outbound = authenticate_with(
            self.client(source).post(start_url),
            source.auth_kind,
            secret,
            profile,
        )?
        .json(&body)
        .timeout(MODELS_TIMEOUT);
        let mut start_has_accept = false;
        for (name, value) in adapter.headers(request, secret) {
            if name.eq_ignore_ascii_case("accept") {
                start_has_accept = true;
            }
            outbound = set_sensitive_header(outbound, &name, &value)?;
        }
        if !start_has_accept {
            outbound = outbound.header(header::ACCEPT, "application/json");
        }
        let response =
            check_status(outbound.send().await.map_err(RelayError::from_transport)?).await?;
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        let started: Value =
            serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
        let id = adapter
            .task_id(&started)
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 512
                    && !id.contains('/')
                    && !id.contains('\\')
                    && !id.contains('?')
                    && !id.contains('#')
            })
            .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?;
        let poll_path = adapter.task_poll_path().replace("{id}", &id);
        let poll_url = security::endpoint_with_path(source, &poll_path)?;
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_secs(adapter.task_timeout_secs());
        loop {
            if std::time::Instant::now() >= deadline {
                return Err(RelayError::new("upstream_response_timeout", 504, true));
            }
            let mut poll = authenticate_with(
                self.client(source).get(poll_url.clone()),
                source.auth_kind,
                secret,
                profile,
            )?
            .timeout(MODELS_TIMEOUT);
            let mut poll_has_accept = false;
            for (name, value) in adapter.headers(request, secret) {
                if name.eq_ignore_ascii_case("accept") {
                    poll_has_accept = true;
                }
                poll = set_sensitive_header(poll, &name, &value)?;
            }
            if !poll_has_accept {
                poll = poll.header(header::ACCEPT, "application/json");
            }
            let response =
                check_status(poll.send().await.map_err(RelayError::from_transport)?).await?;
            let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
            let value: Value =
                serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
            if adapter.task_finished(&value) {
                return adapter
                    .task_reply(&value)
                    .map(|text| serde_json::json!({"text": text}))
                    .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false));
            }
            tokio::time::sleep(std::time::Duration::from_secs(adapter.task_poll_secs())).await;
        }
    }

    /// DeepSeek web: token refresh -> session -> PoW -> object-patch completion.
    ///
    /// The whole chain is a single relay call so the guarded client (network
    /// policy, no redirects, bounded bodies) applies to every hop, and the
    /// CPU-heavy PoW solve runs on a blocking thread instead of a tokio worker.
    /// Returns an already-assembled chat.completion; there is no stream to
    /// replay, because each PoW challenge and session is single-use.
    pub async fn run_deepseek(
        &self,
        source: &Source,
        request: &CanonicalRequest,
        secret: Option<&str>,
    ) -> Result<Value, RelayError> {
        use crate::adapters::deepseek as ds;
        use futures_util::StreamExt;

        let raw = secret
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RelayError::new("source_secret_missing", 503, false))?;
        let credential = ds::parse_credential(raw)
            .map_err(|_| RelayError::new("source_secret_invalid", 400, false))?;
        let base = if source.base_url.trim().is_empty() {
            ds::DEFAULT_BASE.to_owned()
        } else {
            source.base_url.trim().trim_end_matches('/').to_owned()
        };
        let client = self.client(source);
        let base_url = |path: &str| -> Result<url::Url, RelayError> {
            let joined = format!("{base}/{path}");
            url::Url::parse(&joined).map_err(|_| RelayError::new("invalid_source_url", 400, false))
        };
        let send_json = |url: url::Url, headers: &[(String, String)], body: Value| {
            let mut builder = client.post(url);
            for (name, value) in headers {
                builder = builder.header(name.as_str(), value.as_str());
            }
            builder.json(&body).timeout(MODELS_TIMEOUT).send()
        };

        // 1. Refreshed access token (the web endpoint rotates it periodically).
        let token_url = base_url("v0/users/current")?;
        let mut token_request = client.get(token_url);
        for (name, value) in ds::headers(&credential.token) {
            token_request = token_request.header(name.as_str(), value.as_str());
        }
        let response = token_request
            .timeout(MODELS_TIMEOUT)
            .send()
            .await
            .map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(RelayError::new(
                "upstream_authentication_failed",
                401,
                false,
            ));
        }
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
        if ds::api_code(&value) != 0 {
            return Err(RelayError::new(
                "upstream_authentication_failed",
                401,
                false,
            ));
        }
        let token = ds::biz_data(&value)
            .and_then(|data| data.get("token"))
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .unwrap_or(&credential.token)
            .to_owned();
        let headers = ds::headers(&token);

        // 2. Fresh chat session. Every PoW challenge is bound to one session.
        let response = send_json(
            base_url("v0/chat_session/create")?,
            &headers,
            serde_json::json!({}),
        )
        .await
        .map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        if !(200..300).contains(&status) {
            return Err(RelayError::new("upstream_request_rejected", 400, false));
        }
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
        if ds::api_code(&value) != 0 {
            return Err(RelayError::new("upstream_request_rejected", 400, false));
        }
        let session_id = ds::biz_data(&value)
            .and_then(|data| data.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 512)
            .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?
            .to_owned();

        // 3. PoW challenge (retried: a challenge can expire while being solved).
        let mut pow = String::new();
        let mut last_error = false;
        for _ in 0..3 {
            let response = send_json(
                base_url("v0/chat/create_pow_challenge")?,
                &headers,
                serde_json::json!({"target_path": "/api/v0/chat/completion"}),
            )
            .await
            .map_err(RelayError::from_transport)?;
            let status = response.status().as_u16();
            let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
            if !(200..300).contains(&status) {
                return Err(RelayError::new("upstream_request_rejected", 400, false));
            }
            let value: Value =
                serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
            if ds::api_code(&value) != 0 {
                return Err(RelayError::new("upstream_request_rejected", 400, false));
            }
            let challenge = ds::biz_data(&value)
                .and_then(|data| data.get("challenge"))
                .cloned()
                .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?;
            let solved = tokio::task::spawn_blocking(move || {
                crate::adapters::deepseek_pow::pow_header(&challenge)
            })
            .await
            .map_err(|_| RelayError::new("upstream_pow_failed", 502, false))?;
            match solved {
                Ok(header) => {
                    pow = header;
                    last_error = false;
                    break;
                }
                Err(_) => last_error = true,
            }
        }
        if last_error {
            // An unsolved PoW is not a transient fault: the challenge was
            // rejected three times, and replaying would burn more challenges.
            return Err(RelayError::new("upstream_pow_failed", 502, false));
        }

        // 4. Completion: SSE frames are object patches, aggregated here.
        let prompt = ds::flatten(request);
        if prompt.trim().is_empty() {
            return Err(RelayError::new("empty_prompt", 400, false));
        }
        let mut completion_headers = headers.clone();
        completion_headers.push(("x-ds-pow-response".to_owned(), pow));
        let response = send_json(
            base_url("v0/chat/completion")?,
            &completion_headers,
            ds::completion_body(&session_id, request, &prompt),
        )
        .await
        .map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        if status != 200 {
            let _ = read_bounded(response, MAX_MODELS_BYTES).await?;
            return Err(RelayError::new("upstream_request_rejected", 400, false));
        }
        let mut stream = response.bytes_stream();
        let mut decoder = SseDecoder::new();
        let mut patch_buffer = Vec::new();
        let mut content = String::new();
        let mut saw_finished = false;
        let mut saw_frame = false;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(RelayError::from_transport)?;
            for (frame, _) in decoder
                .push_with_event(&chunk)
                .map_err(|_| RelayError::invalid_response())?
            {
                if frame == "[DONE]" {
                    saw_finished = true;
                    continue;
                }
                // FINISHED patches carry no text; feed them to keep state.
                // A frame that does not parse is corruption, not a heartbeat.
                // `unwrap_or(Value::Null)` used to erase that distinction and let
                // the stream continue with content missing.
                let value: Value = match serde_json::from_str(&frame) {
                    Ok(value) => value,
                    Err(_) if frame.trim().is_empty() || frame.trim_start().starts_with(':') => {
                        continue;
                    }
                    Err(_) => return Err(RelayError::invalid_response()),
                };
                if value.get("p").and_then(Value::as_str) == Some("response")
                    && value.get("o").and_then(Value::as_str) == Some("BATCH")
                {
                    let mut patch_state =
                        crate::adapters::deepseek_patch::PatchState::from_wire(&patch_buffer);
                    crate::adapters::deepseek_patch::apply_frame(&mut patch_state, &frame)
                        .map_err(|_| RelayError::invalid_response())?;
                    patch_buffer = patch_state.to_wire();
                    let state = patch_state;
                    saw_finished |= state.finished;
                    continue;
                }
                if let Some(frame) = ds::decode_patch(&mut patch_buffer, &frame)
                    .map_err(|_| RelayError::invalid_response())?
                {
                    if let Some(text) = frame.text {
                        content.push_str(&text);
                        saw_frame = true;
                    }
                }
            }
        }
        let state = crate::adapters::deepseek_patch::PatchState::from_wire(&patch_buffer);
        saw_finished |= state.finished;
        if !saw_frame || !saw_finished {
            return Err(RelayError::new("upstream_response_timeout", 502, false));
        }
        Ok(serde_json::json!({
            "id": format!("chatcmpl-{}", crate::adapters::random_hex(12)),
            "object": "chat.completion",
            "created": 0,
            "model": request.model,
            "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0},
        }))
    }

    /// Map a kuku business code to the error the host reports.
    ///
    /// Business failures arrive inside HTTP 200, so the class cannot come from
    /// the status code. The codes are the reference's auth set; anything else is
    /// treated as transient because it is not attributable to the credential.
    fn kuku_error(code: &str) -> RelayError {
        if crate::adapters::kuku::error_is_auth(code) {
            RelayError::new("upstream_authentication_failed", 401, false)
        } else {
            RelayError::new("upstream_error", 502, false)
        }
    }

    /// Kuku (Baidu GenFlowPro): two id allocations, a sendmsg envelope, then SSE.
    ///
    /// The two `idallochstr` calls use the *same* endpoint and differ only in
    /// which reply field is kept: the first gives the chat id, the second the
    /// reply id. Both are single-use, so a partially completed turn cannot be
    /// replayed — the sequence runs once and returns one completion.
    pub async fn run_kuku(
        &self,
        source: &Source,
        request: &CanonicalRequest,
        secret: Option<&str>,
    ) -> Result<Value, RelayError> {
        use crate::adapters::kuku;

        let raw = secret
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RelayError::new("source_secret_missing", 503, false))?;
        let (bduss, stoken) = kuku::parse_credential(raw)
            .map_err(|_| RelayError::new("source_secret_invalid", 400, false))?;
        let headers = kuku::headers(&bduss, &stoken);
        let query = kuku::query();

        // Both allocations are required before anything is sent downstream.
        let mut ids = Vec::new();
        for _ in 0..2 {
            let mut url = security::endpoint_with_path(source, kuku::PATH_ID_ALLOC)?;
            url.query_pairs_mut().extend_pairs(
                query
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str())),
            );
            let mut outbound = self
                .client(source)
                .post(url)
                .timeout(MODELS_TIMEOUT)
                .json(&serde_json::json!({"channel": "genfp", "gen_type": 3}));
            for (name, value) in &headers {
                outbound = outbound.header(name.as_str(), value.as_str());
            }
            let response = outbound.send().await.map_err(RelayError::from_transport)?;
            let status = response.status().as_u16();
            let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
            if !(200..300).contains(&status) {
                return Err(RelayError::new("upstream_request_rejected", 400, false));
            }
            let value: Value =
                serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
            let data = kuku::check_envelope(&value)
                .map_err(|code| Self::kuku_error(&code))?
                .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?;
            ids.push(data);
        }
        let session_id = ids
            .first()
            .and_then(|data| data.get("chat_id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 512)
            .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?
            .to_owned();
        let reply_id = ids
            .get(1)
            .and_then(|data| data.get("query_id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 512)
            .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?
            .to_owned();
        let turn = kuku::Kuku::turn(request, raw, session_id, reply_id)
            .map_err(|_| RelayError::new("upstream_protocol_unsupported", 400, false))?;
        let think = kuku::Kuku::think_mode(request);

        // The sendmsg hop creates the message; a business error here must stop
        // the run rather than let an empty stream look like an empty answer.
        let mut url = security::endpoint_with_path(source, kuku::PATH_SENDMSG)?;
        url.query_pairs_mut().extend_pairs(
            query
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
        );
        let mut outbound = self
            .client(source)
            .post(url)
            .timeout(MODELS_TIMEOUT)
            .json(&kuku::sendmsg_envelope(&turn, &request.model, think));
        for (name, value) in &headers {
            outbound = outbound.header(name.as_str(), value.as_str());
        }
        let response = outbound.send().await.map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        if !(200..300).contains(&status) {
            return Err(RelayError::new("upstream_request_rejected", 400, false));
        }
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
        kuku::check_envelope(&value).map_err(|code| Self::kuku_error(&code))?;

        // The answer stream.
        let mut url = security::endpoint_with_path(source, kuku::PATH_SSE)?;
        url.query_pairs_mut().extend_pairs(
            query
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
        );
        let mut outbound = self
            .client(source)
            .post(url)
            .timeout(MODELS_TIMEOUT)
            .json(&kuku::sse_payload(&turn, &request.model, think));
        for (name, value) in &headers {
            outbound = outbound.header(name.as_str(), value.as_str());
        }
        let response = outbound.send().await.map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        if status != 200 {
            let _ = read_bounded(response, MAX_MODELS_BYTES).await?;
            return Err(RelayError::new("upstream_request_rejected", 400, false));
        }
        self.kuku_collect(response, request).await
    }

    /// Read the kuku SSE stream into one completion.
    ///
    /// Completion needs both real text and a `MODEL_CALL_END` frame: text alone
    /// means the body stopped mid-answer, and the platform has no sentinel.
    async fn kuku_collect(
        &self,
        response: Response,
        request: &CanonicalRequest,
    ) -> Result<Value, RelayError> {
        use crate::adapters::kuku;
        use futures_util::StreamExt;

        let mut stream = response.bytes_stream();
        let mut decoder = SseDecoder::new();
        let mut content = String::new();
        let mut usage = gateway_domain::Usage::default();
        let mut finish: Option<String> = None;
        let mut saw_text = false;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(RelayError::from_transport)?;
            for (frame, _) in decoder
                .push_with_event(&chunk)
                .map_err(|_| RelayError::invalid_response())?
            {
                if frame == "[DONE]" {
                    continue;
                }
                let Ok(value) = serde_json::from_str::<Value>(&frame) else {
                    continue;
                };
                let (text, _thought, frame_finish, frame_usage) = kuku::frame_delta(&value);
                if !text.is_empty() {
                    content.push_str(&text);
                    saw_text = true;
                }
                if let Some((input, output)) = frame_usage {
                    usage = gateway_domain::Usage {
                        input_tokens: Some(input),
                        output_tokens: Some(output),
                        total_tokens: Some(input + output),
                        ..Default::default()
                    };
                }
                if let Some(reason) = frame_finish {
                    finish = Some(reason);
                }
            }
        }
        if !saw_text || finish.is_none() {
            return Err(RelayError::new("upstream_response_timeout", 502, false));
        }
        Ok(serde_json::json!({
            "id": format!("chatcmpl-{}", crate::adapters::random_hex(12)),
            "object": "chat.completion",
            "created": 0,
            "model": request.model,
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": content},
                "finish_reason": finish.unwrap_or_else(|| "stop".to_owned()),
            }],
            "usage": {
                "prompt_tokens": usage.input_tokens.unwrap_or(0),
                "completion_tokens": usage.output_tokens.unwrap_or(0),
                "total_tokens": usage.total_tokens.unwrap_or(0),
            },
        }))
    }

    /// Qoder: identity hop, then a COSY-signed request whose reply is an
    /// envelope SSE stream.
    ///
    /// The uid needed for the signature comes from an identity endpoint, so the
    /// signature cannot be built before that hop. Both hops use the guarded
    /// client, and the signed path is the compiled-in chat path.
    ///
    /// `account` carries the sign-in's resolved hosts and uid: an enterprise
    /// instance's token must never be sent to the public site, and a stored uid
    /// skips the identity round-trip. `None` keeps the public international site.
    pub async fn run_qoder(
        &self,
        source: &Source,
        request: &CanonicalRequest,
        secret: Option<&str>,
        account: Option<&QoderAccount>,
    ) -> Result<Value, RelayError> {
        use crate::adapters::qoder;
        use futures_util::StreamExt;

        let token = secret
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RelayError::new("source_secret_missing", 503, false))?;
        let client = self.client(source);

        // The chat host: the account's resolved enterprise host, else the source's.
        let chat_source = match account.and_then(|account| account.chat_host.as_deref()) {
            Some(host) => {
                let mut clone = source.clone();
                clone.base_url = host.to_owned();
                clone
            }
            None => source.clone(),
        };
        // The uid: stored at sign-in when known; otherwise read it now. The
        // identity hop lives on the openapi host (the account's resolved one, or
        // the profile's, or the public international site). The identity token is
        // the device token when one was kept — a job token does not serve userinfo.
        let uid = match account.and_then(|account| account.uid.as_deref()) {
            Some(uid) if !uid.is_empty() && uid.len() <= 128 => uid.to_owned(),
            _ => {
                let identity_host = account
                    .and_then(|account| account.identity_host.as_deref())
                    .unwrap_or("https://openapi.qoder.sh");
                let hop_source = {
                    let mut clone = source.clone();
                    clone.base_url = identity_host.to_owned();
                    clone
                };
                let userinfo_path = account
                    .and_then(|account| account.userinfo_path.as_deref())
                    .unwrap_or("api/v1/userinfo");
                let userinfo_url = security::endpoint_with_path(&hop_source, userinfo_path)?;
                let identity_token = account
                    .and_then(|account| account.device_token.as_deref())
                    .unwrap_or(token);
                let response = client
                    .get(userinfo_url)
                    .header(header::AUTHORIZATION, format!("Bearer {identity_token}"))
                    .timeout(MODELS_TIMEOUT)
                    .send()
                    .await
                    .map_err(RelayError::from_transport)?;
                let status = response.status().as_u16();
                if status == 401 || status == 403 {
                    return Err(RelayError::new(
                        "upstream_authentication_failed",
                        401,
                        false,
                    ));
                }
                let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
                let value: Value =
                    serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
                value
                    .get("uid")
                    .or_else(|| value.get("data").and_then(|data| data.get("uid")))
                    .and_then(Value::as_str)
                    .filter(|uid| !uid.is_empty() && uid.len() <= 128)
                    .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?
                    .to_owned()
            }
        };

        let prepared = qoder::Qoder::prepare(request, &uid, token)
            .map_err(|_| RelayError::new("upstream_protocol_unsupported", 400, false))?;
        // The platform's chat path carries its own query string; the host accepts
        // only a relative path, so the query is appended separately (still from
        // a compiled-in constant, never from the request).
        let (chat_path, chat_query) = qoder::CHAT_PATH
            .split_once('?')
            .unwrap_or((qoder::CHAT_PATH, ""));
        let mut chat_url = security::endpoint_with_path(&chat_source, chat_path)?;
        if !chat_query.is_empty() {
            chat_url
                .query_pairs_mut()
                .extend_pairs(url::form_urlencoded::parse(chat_query.as_bytes()).into_owned());
        }
        let signed = prepared
            .cosy
            .headers(&prepared.body, chat_url.as_str(), &prepared.model_key);
        let mut outbound = client
            .post(chat_url)
            .timeout(MODELS_TIMEOUT)
            .body(prepared.body.clone());
        for (name, value) in &signed {
            outbound = outbound.header(name.as_str(), value.as_str());
        }
        let response = outbound.send().await.map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        if status != 200 {
            let _ = read_bounded(response, MAX_MODELS_BYTES).await?;
            return Err(RelayError::new("upstream_request_rejected", 400, false));
        }

        let mut stream = response.bytes_stream();
        let mut decoder = SseDecoder::new();
        let mut content = String::new();
        let mut saw_done = false;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(RelayError::from_transport)?;
            for (frame, _) in decoder
                .push_with_event(&chunk)
                .map_err(|_| RelayError::invalid_response())?
            {
                if frame.trim() == "[DONE]" {
                    saw_done = true;
                    continue;
                }
                // A non-JSON frame is only acceptable when it carries nothing:
                // some platforms emit a bare heartbeat or a keep-alive comment
                // between real frames. A frame that looks like a payload but does
                // not parse is corruption, and skipping it used to drop answer text
                // while still reporting success — the DONE marker that follows made
                // the stream look complete.
                let Ok(value) = serde_json::from_str::<Value>(&frame) else {
                    if frame.trim().is_empty() || frame.trim_start().starts_with(':') {
                        continue;
                    }
                    return Err(RelayError::new("upstream_invalid_response", 502, false));
                };
                if qoder::read_envelope_status(&value).is_err() {
                    return Err(RelayError::new("upstream_error", 502, false));
                }
                if let Some(text) = qoder::read_envelope_text(&value) {
                    content.push_str(&text);
                }
                // The envelope marks its own end explicitly.
                if value
                    .get("body")
                    .and_then(Value::as_str)
                    .is_some_and(|body| body.trim() == "[DONE]")
                {
                    saw_done = true;
                }
            }
        }
        // Without the envelope's own end marker the stream is incomplete.
        if !saw_done || content.trim().is_empty() {
            return Err(RelayError::new("upstream_response_timeout", 502, false));
        }
        Ok(serde_json::json!({
            "id": format!("chatcmpl-{}", crate::adapters::random_hex(12)),
            "object": "chat.completion",
            "created": 0,
            "model": request.model,
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": content},
                "finish_reason": "stop",
            }],
        }))
    }

    /// MonkeyCode: create a task, then read its ACP events over a WebSocket.
    ///
    /// This is the one transport with no HTTP response body: the platform runs a
    /// coding agent inside its own VM and pushes events over the socket. The
    /// socket URL is derived from the same validated source base (only the scheme
    /// changes to ws/wss), so it cannot point anywhere chat could not reach.
    ///
    /// Every exit produces an ending frame: `task-ended`, `task-error`, a close
    /// or transport error, an idle timeout, or the hard total budget. The idle
    /// timer alone is not enough because the platform pings every ten seconds,
    /// which would otherwise keep a stuck task alive forever.
    pub async fn run_monkeycode(
        &self,
        source: &Source,
        request: &CanonicalRequest,
        secret: Option<&str>,
        profile: &TransportProfile,
    ) -> Result<Value, RelayError> {
        use crate::adapters::monkeycode as mc;

        let raw = secret
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RelayError::new("source_secret_missing", 503, false))?;
        let cookie = if raw.contains('=') {
            raw.to_owned()
        } else {
            format!("monkeycode_ai_session={raw}")
        };
        let (prompt, system_prompt) = mc::build_prompt(request);
        if prompt.trim().is_empty() {
            return Err(RelayError::new("empty_prompt", 400, false));
        }
        let client = self.client(source);

        // 1. Model catalogue: a task needs an upstream UUID and a CLI name.
        let models_url = security::endpoint_with_path(source, "api/v1/users/models")?;
        let response = client
            .get(models_url)
            .header(header::COOKIE, cookie.as_str())
            .header(header::USER_AGENT, mc::UA)
            .timeout(MODELS_TIMEOUT)
            .send()
            .await
            .map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        if status == 401 || status == 403 {
            return Err(RelayError::new(
                "upstream_authentication_failed",
                401,
                false,
            ));
        }
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
        let models = value
            .get("data")
            .and_then(|data| data.get("models"))
            .and_then(Value::as_array)
            .or_else(|| value.get("models").and_then(Value::as_array))
            .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?;
        let (model_id, cli_name) = mc::task_target(models, &request.model)
            .ok_or_else(|| RelayError::new("upstream_model_unknown", 400, false))?;

        // 2. Create the task.
        let tasks_url = security::endpoint_with_path(source, "api/v1/users/tasks")?;
        let response = client
            .post(tasks_url)
            .header(header::COOKIE, cookie.as_str())
            .header(header::USER_AGENT, mc::UA)
            .timeout(MODELS_TIMEOUT)
            .json(&mc::task_body(
                &prompt,
                system_prompt.as_deref(),
                &model_id,
                &cli_name,
            ))
            .send()
            .await
            .map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        if !(200..300).contains(&status) {
            return Err(RelayError::new("upstream_request_rejected", 400, false));
        }
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
        let task_id = value
            .get("data")
            .and_then(|data| data.get("id").or_else(|| data.get("task_id")))
            .or_else(|| value.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 512)
            .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?
            .to_owned();

        // 3. The event stream, on the same host as the validated source.
        self.monkeycode_stream(source, request, &cookie, &task_id, profile)
            .await
    }

    /// Open the MonkeyCode task WebSocket and accumulate ACP events.
    ///
    /// The socket URL is derived from `endpoint_with_path` on the same source, so
    /// scheme/host/port come from the configured, validated base; only the scheme
    /// is swapped to ws/wss and the path/query are compiled-in plus the task id.
    async fn monkeycode_stream(
        &self,
        source: &Source,
        request: &CanonicalRequest,
        cookie: &str,
        task_id: &str,
        profile: &TransportProfile,
    ) -> Result<Value, RelayError> {
        use crate::adapters::monkeycode as mc;
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let base = security::base_url(&source.base_url, source.allow_private)?;
        let scheme = if base.scheme() == "https" {
            "wss"
        } else {
            "ws"
        };
        let host = base
            .host_str()
            .ok_or_else(|| RelayError::new("invalid_source_url", 400, false))?;
        let port = base
            .port()
            .map(|port| format!(":{port}"))
            .unwrap_or_default();
        let mut target = format!("{scheme}://{host}{port}/api/v1/users/tasks/stream");
        {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
            query.append_pair("id", task_id);
            query.append_pair("mode", "new");
            target.push('?');
            target.push_str(&query.finish());
        }
        let mut ws_request =
            tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
                target.as_str(),
            )
            .map_err(|_| RelayError::new("invalid_source_url", 400, false))?;
        ws_request.headers_mut().insert(
            header::COOKIE,
            cookie
                .parse()
                .map_err(|_| RelayError::new("source_secret_invalid", 400, false))?,
        );
        ws_request.headers_mut().insert(
            header::USER_AGENT,
            mc::UA
                .parse()
                .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?,
        );
        // The browser client sends a small group of ordinary headers alongside the
        // WebSocket upgrade. The platform's task stream treats the combination as a
        // client fingerprint: sending only Cookie and User-Agent is what made earlier
        // attempts look like an automation script rather than the official client.
        // All of them are constants derived from the *validated* source URL — no
        // caller-supplied Origin or Host ever reaches this request.
        //
        // `Sec-WebSocket-Key`/`Version`/`Upgrade`/`Connection` and the response's
        // `Sec-WebSocket-Accept` check are tungstenite's job (its `handshake`
        // feature); reimplementing them here would risk a subtle protocol mistake
        // for no gain. See `_refs/Agent2API/.../monkeycode/endpoints.rs:138-154`.
        ws_request.headers_mut().insert(
            "accept-language",
            "zh-CN,zh;q=0.9,en;q=0.8"
                .parse()
                .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?,
        );
        ws_request.headers_mut().insert(
            header::CACHE_CONTROL,
            "no-cache"
                .parse()
                .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?,
        );
        ws_request.headers_mut().insert(
            header::PRAGMA,
            "no-cache"
                .parse()
                .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?,
        );
        ws_request.headers_mut().insert(
            header::ORIGIN,
            base.origin()
                .ascii_serialization()
                .parse()
                .map_err(|_| RelayError::new("invalid_source_url", 400, false))?,
        );

        // Connect the socket by hand instead of the crate's `connect` feature:
        // that feature pins rustls 0.22, while this workspace already uses 0.23
        // through reqwest. Doing the TLS step here keeps one rustls version and
        // the same trust roots as HTTPS traffic.
        //
        // The addresses come from `resolve_guarded`, not from connecting by
        // hostname. A WebSocket handshake builds its own TCP stream and so
        // bypasses reqwest's resolver entirely; connecting by name here would step
        // straight around the SSRF guard that this same adapter's HTTP hops go
        // through. Resolving first applies the same name checks, the same
        // every-address validation and the same bounds to both transports.
        let port = base.port_or_known_default().unwrap_or(443);
        let candidates = security::resolve_guarded(host, port, source.allow_private).await?;
        let mut connected = None;
        for address in candidates {
            if let Ok(stream) = tokio::net::TcpStream::connect(address).await {
                connected = Some(stream);
                break;
            }
        }
        let tcp = connected.ok_or_else(|| RelayError::new("upstream_unavailable", 502, true))?;
        // Both arms must yield one type: erase the transport behind a local
        // composite trait, because `AsyncRead + AsyncWrite` cannot be a trait
        // object on its own (neither is an auto trait).
        let transport: Box<dyn Transport> = if scheme == "wss" {
            let mut roots = tokio_rustls::rustls::RootCertStore::empty();
            roots.extend(webpki_roots_certs());
            let config = tokio_rustls::rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let connector = tokio_rustls::TlsConnector::from(std::sync::Arc::new(config));
            let server_name =
                tokio_rustls::rustls::pki_types::ServerName::try_from(host.to_owned())
                    .map_err(|_| RelayError::new("invalid_source_url", 400, false))?;
            let tls = connector
                .connect(server_name, tcp)
                .await
                .map_err(|_| RelayError::new("upstream_unavailable", 502, true))?;
            Box::new(tls)
        } else {
            Box::new(tcp)
        };
        let mut socket = tokio_tungstenite::client_async(ws_request, transport)
            .await
            .map(|(socket, _)| socket)
            .map_err(|_| RelayError::new("upstream_unavailable", 502, true))?;

        // The platform waits for a decision frame before it starts, and its tool
        // calls then proceed without asking the caller. Sending it unconditionally
        // meant the gateway approved remote agent actions on the operator's behalf
        // for every source — a decision this project has no business making by
        // default (REQUIREMENTS puts orchestrating and executing remote agent work
        // out of scope; the gateway relays tool calls, it does not make them
        // happen).
        //
        // Now it is a per-source manifest opt-in. Without it the adapter refuses,
        // so pointing at this platform yields a clear "needs approval" error
        // instead of remote actions nobody agreed to.
        if !profile.auto_approve_remote_actions {
            return Err(RelayError::new("upstream_requires_user_input", 502, false));
        }
        socket
            .send(Message::text("{\"type\":\"auto-approve\"}".to_owned()))
            .await
            .map_err(|_| RelayError::new("upstream_unavailable", 502, true))?;
        let (prompt, _) = mc::build_prompt(request);
        let user_input = serde_json::json!({
            "type": "user-input",
            "data": serde_json::from_str::<Value>(&mc::user_input_payload(&prompt))
                .unwrap_or(Value::Null),
        });
        socket
            .send(Message::text(user_input.to_string()))
            .await
            .map_err(|_| RelayError::new("upstream_unavailable", 502, true))?;

        let mut state = mc::AcpState::default();
        let started = std::time::Instant::now();
        let idle = std::time::Duration::from_secs(mc::IDLE_TIMEOUT_SECS);
        loop {
            // Checked before the wait and never skipped by a heartbeat.
            if mc::total_budget_exceeded(started.elapsed().as_secs()) {
                state.error = Some("TASK_TIMEOUT".to_owned());
                state.done = true;
                break;
            }
            let next = tokio::time::timeout(idle, socket.next()).await;
            let message = match next {
                Err(_) => {
                    state.error = Some("STREAM_IDLE".to_owned());
                    state.done = true;
                    break;
                }
                Ok(None) => {
                    if !state.done {
                        state.error = Some("STREAM_CLOSED".to_owned());
                        state.done = true;
                    }
                    break;
                }
                Ok(Some(Err(_))) => {
                    state.error = Some("STREAM_ERROR".to_owned());
                    state.done = true;
                    break;
                }
                Ok(Some(Ok(message))) => message,
            };
            let text = match message {
                Message::Text(text) => text.to_string(),
                Message::Binary(bytes) => String::from_utf8_lossy(&bytes).to_string(),
                Message::Ping(_) | Message::Pong(_) => continue,
                Message::Close(_) => {
                    if !state.done {
                        state.error = Some("STREAM_CLOSED".to_owned());
                        state.done = true;
                    }
                    break;
                }
                _ => continue,
            };
            let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let kind = frame.get("type").and_then(Value::as_str).unwrap_or("");
            // The platform drops a client that does not answer its ping.
            if kind == "ping" {
                let _ = socket
                    .send(Message::text("{\"type\":\"ping\"}".to_owned()))
                    .await;
                continue;
            }
            // An agent question blocks the task until it is answered. This
            // gateway does not answer it, and it does not skip it either.
            //
            // It used to reply with `answers_json: ""` and `cancelled: false`,
            // which is not a pass-through: it is the gateway answering a question
            // the remote agent asked the *user*, choosing "proceed, no answer" on
            // their behalf, and the task then continues acting on that. That is
            // outside what this project is for — REQUIREMENTS puts orchestrating
            // and executing remote agent work out of scope, and the boundary here
            // exists so a relay cannot silently approve someone else's actions.
            //
            // So: stop, and report it as a failure the caller can see. The reply
            // carries whatever the task produced up to this point so the failure
            // is diagnosable, but it is an error, not a success.
            if kind == "task-running"
                && frame.get("kind").and_then(Value::as_str) == Some("acp_ask_user_question")
            {
                return Err(RelayError::new("upstream_requires_user_input", 502, false));
            }
            state.feed(&frame);
            if state.done {
                break;
            }
        }
        if state.error.is_some() {
            return Err(RelayError::new("upstream_task_failed", 502, false));
        }
        if state.content.trim().is_empty() {
            return Err(RelayError::new("upstream_invalid_response", 502, false));
        }
        let message = if state.tool_calls.is_empty() {
            serde_json::json!({"role": "assistant", "content": state.content})
        } else {
            serde_json::json!({
                "role": "assistant",
                "content": Value::String(state.content.clone()),
                "tool_calls": state.tool_calls,
            })
        };
        Ok(serde_json::json!({
            "id": format!("chatcmpl-{}", crate::adapters::random_hex(12)),
            "object": "chat.completion",
            "created": 0,
            "model": request.model,
            "choices": [{"index": 0, "message": message, "finish_reason": "stop"}],
            "usage": {
                "prompt_tokens": state.prompt_tokens,
                "completion_tokens": state.completion_tokens,
                "total_tokens": state.prompt_tokens + state.completion_tokens,
            },
        }))
    }

    /// A JSON endpoint the gateway calls as part of a *login* exchange, not as
    /// chat traffic.
    ///
    /// Deliberately separate from the chat path: there is no source and no
    /// credential to place yet — the point of the call is to obtain one — and
    /// the platform requires a few fixed headers that have nothing to do with
    /// the chat profile. Going through the same guarded client keeps the
    /// network policy identical (https only, redirects refused, bounded body),
    /// so a login cannot reach anywhere chat could not.
    pub async fn device_login_request(
        &self,
        url: &str,
        method: reqwest::Method,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Result<serde_json::Value, RelayError> {
        // These endpoints are public internet services, so private addresses are
        // refused — the same rule chat sources get, minus the opt-in. The one
        // exception is the loopback override used by the integration test to
        // point this exact code path at a simulated platform; it is only
        // recognised for an explicit `http://127.0.0.1:…` target, so a stray
        // environment variable cannot redirect a real login anywhere.
        let loopback_test = url.starts_with("http://127.0.0.1:")
            || url.starts_with("http://localhost:")
            || url.starts_with("https://127.0.0.1:");
        if !loopback_test {
            // Check the origin, not the query. `base_url` refuses any URL carrying a
            // query because it guards *chat* destinations, where a query could
            // redirect a credential. A login endpoint that takes `?platform=` is
            // legitimate — and passing the full URL made this return 400
            // `invalid_source_url` before any request went out, which the caller then
            // reported as "the platform refused the login".
            let origin = url.split_once('?').map_or(url, |(head, _)| head);
            security::base_url(origin, false)?;
        }
        let mut request = self
            .public_client
            .request(method.clone(), url)
            .timeout(MODELS_TIMEOUT);
        // The caller declares the content type along with the body it encoded.
        // Defaulting to JSON here silently overrode it: a form-encoded grant posted
        // as `application/json` is rejected by every OAuth platform, and the 4xx
        // then read as "the platform refuses this login".
        let mut content_type = "application/json";
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("content-type") {
                content_type = *value;
                continue;
            }
            request = request.header(*name, *value);
        }
        if let Some(body) = body {
            request = request
                .header(header::CONTENT_TYPE, content_type)
                .body(body.to_owned());
        }
        let response = request.send().await.map_err(RelayError::from_transport)?;
        let status = response.status();
        if !status.is_success() {
            // The body is not echoed: it can contain account state, and the
            // caller only needs to know the exchange did not succeed.
            //
            // The upstream status is carried in `status` so the caller can tell
            // "the platform refused this login" (401/403/404 — no retry will help,
            // the operator must paste a credential instead) from "the endpoint did
            // not answer" (5xx/timeout — worth retrying). Collapsing both into one
            // code made every client-reverse-proxy login look like a gateway fault.
            return Err(RelayError::new(
                "login_request_failed",
                status.as_u16(),
                status.is_server_error(),
            ));
        }
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())
    }

    /// The same request, but a non-2xx answer is returned to the caller instead of
    /// becoming an error.
    ///
    /// Device authorization uses HTTP status as its "not yet" vocabulary: Qoder
    /// answers 404, MiniMax answers 400 with `authorization_pending`. Collapsing
    /// those into one error would make a login that is simply waiting look like a
    /// failure, so the status and body are handed back for the caller to judge.
    pub async fn device_login_poll(
        &self,
        url: &str,
        method: reqwest::Method,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Result<(u16, String), RelayError> {
        let loopback_test = url.starts_with("http://127.0.0.1:")
            || url.starts_with("http://localhost:")
            || url.starts_with("https://127.0.0.1:");
        if !loopback_test {
            // Validate the origin only: several platforms put the pending grant in
            // the **query string** (Qoder's `?nonce=&verifier=`), and `base_url`
            // refuses any URL that carries a query because it guards chat
            // destinations.
            let origin = url.split_once('?').map_or(url, |(head, _)| head);
            security::base_url(origin, false)?;
        }
        // The method and content type follow the platform: Qoder polls with a GET
        // and no body, RFC 8628 platforms POST a form, WorkBuddy POSTs JSON.
        let mut content_type = "application/json";
        let mut request = self
            .public_client
            .request(method.clone(), url)
            .timeout(MODELS_TIMEOUT);
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("content-type") {
                content_type = *value;
                continue;
            }
            request = request.header(*name, *value);
        }
        if let Some(body) = body {
            request = request
                .header(header::CONTENT_TYPE, content_type)
                .body(body.to_owned());
        }
        let response = request.send().await.map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        // A body that is not JSON is not a failure here: a waiting answer may be
        // empty. The caller decides what an unreadable body means.
        Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// POST a form to an OAuth2 token endpoint the administrator configured,
    /// through the same guarded transport as chat traffic: private addresses
    /// need explicit opt-in, redirects are refused and the answer is bounded.
    /// The response body is returned for the caller to interpret; error
    /// payloads are deliberately not echoed — only the sanitized code is.
    pub async fn token_request(
        &self,
        url: &str,
        allow_private: bool,
        form: &[(&str, &str)],
    ) -> Result<serde_json::Value, RelayError> {
        security::base_url(url, allow_private)?;
        let client = if allow_private {
            &self.private_client
        } else {
            &self.public_client
        };
        let request = client
            .post(url)
            .header(header::ACCEPT, "application/json")
            .form(form)
            .timeout(MODELS_TIMEOUT);
        let response = request.send().await.map_err(RelayError::from_transport)?;
        let status = response.status();
        if !status.is_success() {
            // OAuth token endpoints commonly answer 400 (not 401) for
            // invalid_grant / invalid_client. Inspect only the bounded body's
            // error code to classify the refusal; nothing else is echoed.
            let bytes =
                tokio::time::timeout(ERROR_BODY_TIMEOUT, read_bounded(response, MAX_ERROR_BYTES))
                    .await
                    .unwrap_or(Ok(Vec::new()))
                    .unwrap_or_default();
            let oauth_error = serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|value| {
                    value
                        .get("error")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                });
            let relay_error = match status.as_u16() {
                401 | 403 => RelayError::new("upstream_authentication_failed", 502, false),
                _ => match oauth_error.as_deref() {
                    Some("invalid_grant" | "invalid_client" | "unauthorized_client") => {
                        RelayError::new("upstream_authentication_failed", 502, false)
                    }
                    _ => RelayError::new("upstream_request_rejected", status.as_u16(), false),
                },
            };
            return Err(relay_error);
        }
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())
    }

    /// Same as [`Self::token_request`], but OAuth error payloads are classified
    /// instead of flattened. Device-code polling needs the difference between
    /// `authorization_pending` (keep waiting) and a refused grant.
    pub async fn token_request_classified(
        &self,
        url: &str,
        allow_private: bool,
        form: &[(&str, &str)],
    ) -> Result<serde_json::Value, OAuthFailure> {
        self.token_request_with(url, allow_private, form, TokenEncoding::Form)
            .await
    }

    /// Token endpoint exchange with an explicit request encoding.
    ///
    /// RFC 6749 token endpoints take `application/x-www-form-urlencoded`, which
    /// is the default for a generic connector. Some vendor endpoints — the
    /// Claude Code preset among them — only accept a JSON body, so a platform
    /// connector can ask for that without every generic connector changing.
    /// Both encodings share the same classification, size limits and timeouts.
    pub async fn token_request_with(
        &self,
        url: &str,
        allow_private: bool,
        form: &[(&str, &str)],
        encoding: TokenEncoding,
    ) -> Result<serde_json::Value, OAuthFailure> {
        security::base_url(url, allow_private).map_err(|_| OAuthFailure::Transport)?;
        let client = if allow_private {
            &self.private_client
        } else {
            &self.public_client
        };
        let request = match encoding {
            TokenEncoding::Form => client.post(url).form(form),
            TokenEncoding::Json => {
                let body: serde_json::Map<String, serde_json::Value> = form
                    .iter()
                    .map(|(key, value)| ((*key).to_owned(), serde_json::Value::from(*value)))
                    .collect();
                client.post(url).json(&body)
            }
        };
        let request = request
            .header(header::ACCEPT, "application/json")
            .timeout(MODELS_TIMEOUT);
        let response = request.send().await.map_err(|_| OAuthFailure::Transport)?;
        let status = response.status();
        if !status.is_success() {
            let bytes =
                tokio::time::timeout(ERROR_BODY_TIMEOUT, read_bounded(response, MAX_ERROR_BYTES))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
            let code = serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|value| {
                    value
                        .get("error")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                });
            return Err(match code.as_deref() {
                Some("authorization_pending") => OAuthFailure::Pending,
                Some("slow_down") => OAuthFailure::SlowDown,
                Some("access_denied") => OAuthFailure::Denied,
                Some("expired_token") => OAuthFailure::Expired,
                Some("invalid_grant" | "invalid_client" | "unauthorized_client") => {
                    OAuthFailure::Denied
                }
                _ if status.as_u16() == 401 || status.as_u16() == 403 => OAuthFailure::Denied,
                _ => OAuthFailure::Other,
            });
        }
        let bytes = read_bounded(response, MAX_MODELS_BYTES)
            .await
            .map_err(|_| OAuthFailure::Transport)?;
        serde_json::from_slice(&bytes).map_err(|_| OAuthFailure::Other)
    }
}

/// How a token endpoint expects its request body (see
/// [`OpenAiRelay::token_request_with`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenEncoding {
    /// `application/x-www-form-urlencoded` — RFC 6749 standard.
    Form,
    /// `application/json` — required by some vendor endpoints.
    Json,
}

/// Why a token-endpoint exchange did not produce a token. Codes are fixed so a
/// caller can act on them without ever seeing provider text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthFailure {
    /// Device flow: the user has not finished yet.
    Pending,
    /// Device flow: the provider asked us to poll less often.
    SlowDown,
    /// The grant was refused; the user must re-authorize.
    Denied,
    /// The device or authorization code expired.
    Expired,
    /// Network or transport failure.
    Transport,
    /// Anything else (unexpected status or body).
    Other,
}

/// Build the outbound body, renaming mapped fields and adding fixed constants.
///
/// Only slots the gateway already understands can be renamed, and nothing is
/// invented: absent optional fields stay absent so an upstream never receives a
/// `null` it did not ask for.
/// The standard OpenAI chat body for a canonical request (no field remapping).
/// Used by the package-chat path, where the plugin's loader owns any reshaping.
pub fn openai_chat_body(request: &CanonicalRequest) -> Result<serde_json::Value, RelayError> {
    request_body(request, &RequestFieldMap::default())
}

fn request_body(
    request: &CanonicalRequest,
    fields: &RequestFieldMap,
) -> Result<serde_json::Value, RelayError> {
    let name = |mapped: &Option<String>, canonical: &str| {
        mapped.clone().unwrap_or_else(|| canonical.to_owned())
    };
    let mut body = serde_json::Map::new();
    body.insert(
        name(&fields.model, "model"),
        serde_json::json!(request.model),
    );
    body.insert(
        name(&fields.messages, "messages"),
        serde_json::to_value(&request.messages).map_err(|_| RelayError::invalid_request())?,
    );
    // Always sent, matching the canonical serialization this replaces: an upstream
    // that sees no `stream` member may behave differently from one that sees false.
    body.insert(
        name(&fields.stream, "stream"),
        serde_json::Value::Bool(request.stream),
    );
    if let Some(max_tokens) = request.max_tokens {
        body.insert(
            name(&fields.max_tokens, "max_tokens"),
            serde_json::json!(max_tokens),
        );
    }
    if let Some(temperature) = request.temperature {
        body.insert(
            name(&fields.temperature, "temperature"),
            serde_json::json!(temperature),
        );
    }
    if let Some(tools) = &request.tools {
        body.insert(
            name(&fields.tools, "tools"),
            serde_json::to_value(tools).map_err(|_| RelayError::invalid_request())?,
        );
    }
    if let Some(choice) = &request.tool_choice {
        body.insert(
            name(&fields.tool_choice, "tool_choice"),
            serde_json::to_value(choice).map_err(|_| RelayError::invalid_request())?,
        );
    }
    for (key, value) in &fields.fixed {
        body.insert(key.clone(), serde_json::Value::String(value.clone()));
    }
    Ok(serde_json::Value::Object(body))
}

fn validate_profile(profile: &TransportProfile) -> Result<(), RelayError> {
    let invalid = || RelayError::new("invalid_plugin_profile", 500, false);
    let validate_name = |name: &str| -> Result<(), RelayError> {
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(invalid());
        }
        header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid())?;
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "host"
                | "content-type"
                | "content-length"
                | "connection"
                | "transfer-encoding"
                | "accept"
                | "te"
                | "trailer"
                | "upgrade"
                | "keep-alive"
                | "proxy-authorization"
                | "proxy-authenticate"
                | "expect"
                | "origin"
                | "referer"
                | "x-gateway-admin"
                | "authorization"
        ) {
            return Err(invalid());
        }
        Ok(())
    };
    if let AuthPlacement::Header(name) = &profile.auth {
        validate_name(name)?;
    }
    match (&profile.api_version_header, &profile.api_version) {
        (None, None) => {}
        (Some(name), Some(value)) => {
            validate_name(name)?;
            if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
                return Err(invalid());
            }
            header::HeaderValue::from_str(value).map_err(|_| invalid())?;
            if let AuthPlacement::Header(auth_name) = &profile.auth {
                if name.eq_ignore_ascii_case(auth_name) {
                    return Err(invalid());
                }
            }
        }
        _ => return Err(invalid()),
    }
    // Field names are re-validated here as well: a caller can construct a profile
    // directly, so the relay cannot rely on descriptor validation having run.
    // Occupied names are the **effective** ones — rename or canonical — for every
    // slot; validating only explicit renames would miss `model = "messages"`
    // colliding with the unrenamed messages slot, or `fixed.model` overwriting
    // the unrenamed model slot.
    let canonical = [
        ("model", &profile.request_fields.model),
        ("messages", &profile.request_fields.messages),
        ("stream", &profile.request_fields.stream),
        ("max_tokens", &profile.request_fields.max_tokens),
        ("temperature", &profile.request_fields.temperature),
        ("tools", &profile.request_fields.tools),
        ("tool_choice", &profile.request_fields.tool_choice),
    ];
    let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for (slot, name) in canonical {
        let effective: &str = name.as_deref().unwrap_or(slot);
        if effective.is_empty()
            || effective.len() > 64
            || effective
                .chars()
                .any(|c| c.is_control() || matches!(c, '.' | '[' | ']' | '"' | '\\'))
        {
            return Err(invalid());
        }
        if !seen.insert(effective) {
            return Err(invalid());
        }
    }
    for (key, value) in &profile.request_fields.fixed {
        if key.is_empty()
            || key.len() > 64
            || seen.contains(key.as_str())
            || key
                .chars()
                .any(|c| c.is_control() || matches!(c, '.' | '[' | ']' | '"' | '\\'))
            || value.len() > 4096
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn build_client(allow_private: bool) -> Result<Client, RelayError> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .pool_idle_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(8)
        .dns_resolver(std::sync::Arc::new(security::GuardedResolver::new(
            allow_private,
        )))
        .build()
        .map_err(|_| RelayError::new("relay_initialization_failed", 500, false))
}

/// Look up one named field in a compound login credential.
///
/// A byte stream that can be read and written, so a plain TCP socket and a TLS
/// stream can share one binding for the WebSocket handshake.
trait Transport: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Transport for T {}

/// The trust anchors the workspace already ships for HTTPS traffic.
///
/// Reusing them keeps the WebSocket hop on the same trust roots as every other
/// outbound request: a second, differently-sourced root list would be a second
/// trust decision nobody reviewed.
fn webpki_roots_certs() -> Vec<tokio_rustls::rustls::pki_types::TrustAnchor<'static>> {
    webpki_roots::TLS_SERVER_ROOTS.to_vec()
}

/// Read `content="..."` from the `<meta>` tag that mentions `name`.
///
/// The whole tag is examined, not the text after the key: HTML attribute order
/// is not fixed, so `<meta content="X" id="meta-token">` is valid and a
/// search-forward implementation would miss it.
fn html_meta_content(html: &str, name: &str) -> Option<String> {
    let at = html.find(name)?;
    let tag_start = html[..at].rfind('<')?;
    let tag_end = html[at..].find('>').map(|offset| at + offset)?;
    let tag = &html[tag_start..tag_end];
    // Ensure the name really is an attribute of this tag, not page text before it.
    if !tag.contains(name) {
        return None;
    }
    let content_start = tag.find("content=\"")? + "content=\"".len();
    let tail = &tag[content_start..];
    let content_end = tail.find('"')?;
    Some(tail[..content_end].to_owned())
}

/// Only the two shapes the platforms issue are accepted: a JSON object and a
/// `key=value;` cookie transcript. A field name comes from an adapter constant,
/// never from a request, so this cannot be used to read arbitrary credential
/// bytes into a URL.
pub(crate) fn credential_field(
    raw: &str,
    field: adapters::CredentialField,
) -> Result<String, RelayError> {
    let invalid = || RelayError::new("source_secret_invalid", 400, false);
    match field {
        adapters::CredentialField::Raw => Ok(raw.to_owned()),
        adapters::CredentialField::Named(name) => {
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) {
                return map
                    .get(name)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| {
                        // These two spellings appear in real exports, mixed.
                        let alternate = match name {
                            "ph_token" => "xiaomichatbot_ph",
                            "service_token" => "serviceToken",
                            "user_id" => "userId",
                            other => other,
                        };
                        map.get(alternate)
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .ok_or_else(invalid);
            }
            let needle = format!("{name}=");
            let alternate = match name {
                "ph_token" => "xiaomichatbot_ph=",
                "service_token" => "serviceToken=",
                "user_id" => "userId=",
                other => other,
            };
            let alternate = alternate.to_string();
            raw.split(';')
                .map(str::trim)
                .find_map(|part| {
                    part.strip_prefix(&needle)
                        .or_else(|| part.strip_prefix(&alternate))
                })
                .map(str::to_owned)
                .ok_or_else(invalid)
        }
    }
}

/// Execute one adapter-declared preparation request and extract its id.
///
/// The id is returned as a one-field JSON value under the header name the
/// adapter will use, so `build` can place it in the body. Network policy,
/// redirect handling, credentials and size limits are the same as for chat: a
/// preparation request is still a request to an upstream, and must not be a
/// way around any of those rules.
/// Resolve the GCP project a Cloud Code account is bound to.
///
/// The token is the account's own OAuth credential, taken from a named field of
/// the compound secret. The project may travel with the credential; otherwise the
/// platform is asked, and a one-time onboarding is polled when it has not been
/// provisioned yet. Every value is length/character checked before it reaches a
/// URL or a header, and no upstream message is ever surfaced to the caller.
async fn run_project_probe(
    client: &reqwest::Client,
    source: &Source,
    secret: Option<&str>,
    probe: &adapters::ProjectProbe,
) -> Result<String, RelayError> {
    let raw = secret
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RelayError::new("source_secret_missing", 503, false))?;
    // A credential that already carries the project saves a control-plane call
    // and works even when the account has no Code Assist console access.
    if let Ok(project) = credential_field(raw, probe.project_field) {
        let project = project.trim();
        if !project.is_empty() && project.len() <= 128 {
            return Ok(project.to_owned());
        }
    }
    let token = credential_field(raw, probe.token_field)?;
    if token.is_empty() {
        return Err(RelayError::new("source_secret_invalid", 400, false));
    }
    let extract = |value: &Value| -> Option<String> {
        for path in probe.project_paths {
            let mut current = value;
            let mut found_path = true;
            for segment in path.split('.').filter(|part| !part.is_empty()) {
                match current.get(segment) {
                    Some(next) => current = next,
                    None => {
                        found_path = false;
                        break;
                    }
                }
            }
            if !found_path {
                continue;
            }
            let found = match current {
                Value::String(s) => s.trim().to_owned(),
                Value::Object(o) => o
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned(),
                _ => String::new(),
            };
            if !found.is_empty() && found.len() <= 128 {
                return Some(found);
            }
        }
        None
    };
    let post = |url: reqwest::Url, body: Value, ua: &str| {
        client
            .post(url)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "*/*")
            .header(header::USER_AGENT, ua)
            .json(&body)
            .timeout(std::time::Duration::from_secs(30))
            .send()
    };
    let load_url = security::endpoint_with_path(source, probe.load_path)?;
    let response = post(
        load_url,
        serde_json::json!({"metadata": {"ideType": "ANTIGRAVITY"}}),
        probe.user_agent,
    )
    .await
    .map_err(RelayError::from_transport)?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(RelayError::new(
            "upstream_authentication_failed",
            if status == 401 || status == 403 {
                401
            } else {
                502
            },
            false,
        ));
    }
    let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if let Some(project) = extract(&value) {
        return Ok(project);
    }
    // No project yet: onboarding is asynchronous, so poll a bounded number of
    // times. A tier id in the first reply selects the account's plan.
    let tier = if probe.tier_path.is_empty() {
        "free-tier".to_owned()
    } else {
        let mut current = &value;
        for segment in probe.tier_path.split('.').filter(|part| !part.is_empty()) {
            current = current.get(segment).unwrap_or(&Value::Null);
        }
        current.as_str().unwrap_or("free-tier").to_owned()
    };
    let onboard_url = security::endpoint_with_path(source, probe.onboard_path)?;
    let mut last = Value::Null;
    for attempt in 0..5u32 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        }
        let response = post(
            onboard_url.clone(),
            serde_json::json!({
                "tier_id": tier,
                "metadata": {"ide_type": "ANTIGRAVITY", "ide_version": "2.9.1", "ide_name": "antigravity"}
            }),
            probe.user_agent,
        )
        .await
        .map_err(RelayError::from_transport)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(RelayError::new(
                "upstream_authentication_failed",
                401,
                false,
            ));
        }
        let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
        last = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if let Some(project) = extract(&last) {
            return Ok(project);
        }
    }
    let _ = last;
    Err(RelayError::new("upstream_invalid_response", 502, false))
}

async fn run_prepare(
    client: &reqwest::Client,
    source: &Source,
    secret: Option<&str>,
    profile: &TransportProfile,
    prepare: &adapters::PrepareRequest,
    adapter: Option<&'static dyn adapters::PlatformAdapter>,
) -> Result<Value, RelayError> {
    // A project probe owns its own request sequence; no id-path preparation is
    // needed when that is the only reason for the prepare hook.
    if let Some(probe) = &prepare.probe {
        let project = run_project_probe(client, source, secret, probe).await?;
        let mut out = serde_json::Map::new();
        out.insert("project".to_owned(), Value::String(project));
        return Ok(Value::Object(out));
    }
    // An empty path means the source root itself: a bootstrap page served at `/`.
    let mut url = if prepare.path.is_empty() {
        security::base_url(&source.base_url, source.allow_private)?
    } else {
        security::endpoint_with_path(source, &prepare.path)?
    };
    // A fixed query is accepted only from the adapter declaration. Every pair is
    // appended through `Url`, so a value containing `&` or `#` cannot introduce
    // extra parameters or a fragment.
    if let Some(query) = &prepare.query {
        let pairs: Vec<(String, String)> = query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (key.to_owned(), value.to_owned())
            })
            .collect();
        url.query_pairs_mut().extend_pairs(pairs);
    }
    // One credential field may be added, and only as one already-named query
    // value. `Url` performs the encoding, so `&` or `#` inside the value cannot
    // introduce a second parameter or a fragment.
    if let Some(spec) = &prepare.query_credential {
        let raw = secret
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RelayError::new("source_secret_missing", 503, false))?;
        let value = credential_field(raw, spec.field)?;
        if value.is_empty() {
            return Err(RelayError::new("source_secret_invalid", 400, false));
        }
        url.query_pairs_mut().append_pair(spec.query_name, &value);
    }
    let mut request = match prepare.method {
        adapters::PrepareMethod::Post => {
            authenticate_with(client.post(url), source.auth_kind, secret, profile)?
        }
        adapters::PrepareMethod::Get => {
            authenticate_with(client.get(url), source.auth_kind, secret, profile)?
        }
    };
    // The preparation hop must authenticate the same way the chat hop does. An
    // adapter that owns the credential (auth_placement = none) supplies it here
    // through its own headers, or the hop would go out unauthenticated.
    if let Some(adapter) = adapter {
        for (name, value) in adapter.headers(&CanonicalRequest::default(), secret) {
            request = request.header(name, value);
        }
    }
    let request = match prepare.method {
        adapters::PrepareMethod::Post => request
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, "application/json")
            .json(&prepare.body),
        // A bootstrap page is HTML; asking for JSON would get the wrong document.
        adapters::PrepareMethod::Get => request.header(header::ACCEPT, "text/html"),
    }
    .timeout(MODELS_TIMEOUT);
    let response = check_status(request.send().await.map_err(RelayError::from_transport)?).await?;
    let bytes = read_bounded(response, MAX_MODELS_BYTES).await?;
    let id: String = match prepare.extract {
        adapters::ExtractRule::Json => {
            let value: Value =
                serde_json::from_slice(&bytes).map_err(|_| RelayError::invalid_response())?;
            // A dotted path is enough for the real platforms: `data.id`, `id`,
            // `data.data.id`. Rejecting anything more complex is deliberate — a
            // path expression would make this a general transformation language.
            let mut current = &value;
            for segment in prepare.id_path.split('.').filter(|part| !part.is_empty()) {
                current = current
                    .get(segment)
                    .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?;
            }
            current
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 512)
                .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?
                .to_owned()
        }
        adapters::ExtractRule::HtmlMeta(name) => {
            let html = String::from_utf8_lossy(&bytes);
            html_meta_content(&html, name)
                .filter(|id| !id.is_empty() && id.len() <= 512)
                .ok_or_else(|| RelayError::new("upstream_invalid_response", 502, false))?
        }
    };
    let id = id.as_str();
    // The id is safe to embed: it was length-checked and is restricted to
    // characters that cannot change the path structure.
    if prepare.id_in_path
        && !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(RelayError::new("upstream_invalid_response", 502, false));
    }
    let mut out = serde_json::Map::new();
    if prepare.id_in_path {
        out.insert("path_id".to_owned(), Value::String(id.to_owned()));
    } else {
        out.insert(prepare.id_header.clone(), Value::String(id.to_owned()));
    }
    Ok(Value::Object(out))
}

/// Resolve the key a signing scheme uses.
///
/// `secret` means the source's own credential. `fixed:<value>` is a published
/// protocol constant that ships inside the platform's own client: it identifies
/// the client and authorises nothing by itself, so it is written into the
/// manifest rather than stored as a credential. Anything else is a manifest bug
/// and fails closed — signing with the wrong key would look like an expired
/// account.
fn signing_key(
    scheme: &signing::SigningScheme,
    secret: Option<&str>,
) -> Result<String, RelayError> {
    let invalid = || RelayError::new("invalid_plugin_profile", 500, false);
    match scheme.key_from.as_deref() {
        // The default is the account credential: that is what a real signature is
        // for.
        None | Some("secret") => secret
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| RelayError::new("source_secret_missing", 503, false)),
        Some(fixed) => fixed
            .strip_prefix("fixed:")
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .ok_or_else(invalid),
    }
}

/// Apply the manifest's fixed headers.
///
/// A value may be one of a small set of placeholders, resolved per request:
///
/// * `${traceparent}` — a fresh W3C trace context.
/// * `${random:<n>}` — `n` hex characters of fresh randomness.
/// * `${secret_hash:<n>}` — `n` leading hex characters of SHA-256(secret).
///
/// These exist because several upstreams gate on client metadata that has to be
/// stable or fresh in a specific way. The trace header must differ per request —
/// one upstream stalls until timeout when it is absent *or* repeated — while an
/// identity derived from the credential must be stable across requests, because a
/// value that changes per request is itself a gateway fingerprint.
///
/// Everything else is sent verbatim. Names and values were validated when the
/// manifest loaded, so a failure here means the profile was built by something
/// other than the loader; it still fails closed rather than sending a request
/// with a half-built header set.
fn apply_fixed_headers(
    mut request: RequestBuilder,
    profile: &TransportProfile,
    secret: Option<&str>,
    body: Option<&Value>,
) -> Result<RequestBuilder, RelayError> {
    for (name, value) in &profile.fixed_headers {
        let header_name = header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
        let value = resolve_placeholder(value, secret, body)?;
        let header_value = header::HeaderValue::from_str(&value)
            .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
        request = request.header(header_name, header_value);
    }
    Ok(request)
}

/// Resolve a fixed-header value, substituting a placeholder when the whole value
/// is one.
fn resolve_placeholder(
    value: &str,
    secret: Option<&str>,
    body: Option<&Value>,
) -> Result<String, RelayError> {
    // A conversation id that stays the same for the whole conversation. One
    // upstream buckets its prompt cache by this header, so a fresh value per
    // request makes every long conversation miss the cache and cost several times
    // more credits. Derived from the conversation's own opening rather than from
    // the credential: two different conversations must not share a bucket.
    if value == "${conversation_id}" {
        return conversation_id(body);
    }
    if value == "${traceparent}" {
        return Ok(fresh_traceparent());
    }
    if let Some(rest) = value.strip_prefix("${random:") {
        let count = rest
            .strip_suffix('}')
            .and_then(|digits| digits.parse::<usize>().ok())
            .filter(|count| (1..=128).contains(count))
            .ok_or_else(|| RelayError::new("invalid_plugin_profile", 500, false))?;
        return Ok(random_hex(count));
    }
    if let Some(rest) = value.strip_prefix("${secret_hash:") {
        let count = rest
            .strip_suffix('}')
            .and_then(|digits| digits.parse::<usize>().ok())
            .filter(|count| (1..=64).contains(count))
            .ok_or_else(|| RelayError::new("invalid_plugin_profile", 500, false))?;
        let secret = secret
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RelayError::new("source_secret_missing", 503, false))?;
        use sha2::{Digest, Sha256};
        let digest: String = Sha256::digest(secret.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        return Ok(digest[..count].to_owned());
    }
    // Not a placeholder: send as declared.
    Ok(value.to_owned())
}

/// `count` hex characters of fresh randomness.
fn random_hex(count: usize) -> String {
    use rand::RngCore;
    let mut bytes = vec![0u8; count.div_ceil(2)];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let mut out: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    out.truncate(count);
    out
}

/// A stable id for one conversation, in UUID shape.
///
/// Derived from what identifies a conversation and never changes during it: the
/// system/developer instructions plus the **first** user message. Later turns are
/// deliberately excluded — including them would make the id change on every
/// request, which is exactly the failure this exists to avoid, because one
/// upstream buckets its prompt cache by this value.
///
/// The output is formatted as a UUID because that is the shape the upstream
/// expects; it is not a random identifier and carries no information beyond
/// "these requests belong together".
fn conversation_id(body: Option<&Value>) -> Result<String, RelayError> {
    // A fallback is required rather than an error: without a body (a model-list
    // probe) there is still a request to make, and refusing it would break
    // probing on a source that otherwise works.
    const FALLBACK: &str = "00000000-0000-0000-0000-000000000000";
    let Some(messages) = body
        .and_then(|value| value.get("messages"))
        .and_then(Value::as_array)
    else {
        return Ok(FALLBACK.to_owned());
    };
    let text_of = |message: &Value| -> String {
        match message.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(""),
            _ => String::new(),
        }
    };
    let mut seed = String::new();
    let mut first_user: Option<String> = None;
    for message in messages {
        let role = message.get("role").and_then(Value::as_str).unwrap_or("");
        if role == "system" || role == "developer" {
            seed.push_str(role);
            seed.push(':');
            seed.push_str(&text_of(message));
            seed.push('\n');
        } else if role == "user" && first_user.is_none() {
            first_user = Some(text_of(message));
        }
    }
    if let Some(user) = first_user {
        seed.push_str("user:");
        seed.push_str(&user);
        seed.push('\n');
    }
    if seed.is_empty() {
        return Ok(FALLBACK.to_owned());
    }
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(seed.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &digest[0..8],
        &digest[8..12],
        &digest[12..16],
        &digest[16..20],
        &digest[20..32]
    ))
}

/// A W3C `traceparent` value: `00-<32 hex>-<16 hex>-01`.
///
/// Random per request. Non-cryptographic randomness is enough — the value only
/// correlates logs — but it must not repeat, because one upstream treats a
/// repeated trace as a replayed request and stalls.
fn fresh_traceparent() -> String {
    use rand::RngCore;
    let mut trace = [0u8; 16];
    let mut span = [0u8; 8];
    let mut rng = rand::rngs::OsRng;
    rng.fill_bytes(&mut trace);
    rng.fill_bytes(&mut span);
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    format!("00-{}-{}-01", hex(&trace), hex(&span))
}

/// Attach a header-placed signature to an outbound request.
fn apply_signature(
    mut request: RequestBuilder,
    signed: Option<signing::Signed>,
) -> Result<RequestBuilder, RelayError> {
    let Some(signed) = signed else {
        return Ok(request);
    };
    if let signing::Placement::Header { name } = &signed.placement {
        request = set_sensitive_header(request, name, &signed.signature)?;
    }
    if let Some(signing::Placement::Header { name }) = &signed.timestamp_placement {
        if let Some(timestamp) = signed.timestamp.as_deref() {
            request = set_sensitive_header(request, name, timestamp)?;
        }
    }
    if let Some(signing::Placement::Header { name }) = &signed.key_placement {
        if let Some(key) = signed.resolved_key.as_deref() {
            request = set_sensitive_header(request, name, key)?;
        }
    }
    Ok(request)
}

/// Set a header whose value derives from a credential, so it must never be
/// logged.
fn set_sensitive_header(
    request: RequestBuilder,
    name: &str,
    value: &str,
) -> Result<RequestBuilder, RelayError> {
    let name = header::HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
    let mut value = header::HeaderValue::from_str(value)
        .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
    value.set_sensitive(true);
    Ok(request.header(name, value))
}

fn bearer_value(secret: &str) -> Result<header::HeaderValue, RelayError> {
    if secret.is_empty() || secret.len() > 8192 || !secret.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(RelayError::new("source_secret_invalid", 400, false));
    }
    let mut value = header::HeaderValue::from_str(&format!("Bearer {secret}"))
        .map_err(|_| RelayError::new("source_secret_invalid", 400, false))?;
    value.set_sensitive(true);
    Ok(value)
}

/// Applies the credential according to the plugin's declared placement.
///
/// The source's own `auth_kind` still governs whether a credential is expected at
/// all: a profile cannot make the gateway send a stored secret for a source the
/// user configured as unauthenticated.
fn authenticate_with(
    mut request: RequestBuilder,
    kind: AuthKind,
    secret: Option<&str>,
    profile: &TransportProfile,
) -> Result<RequestBuilder, RelayError> {
    if let (Some(name), Some(value)) = (&profile.api_version_header, &profile.api_version) {
        let name = header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
        let value = header::HeaderValue::from_str(value)
            .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
        request = request.header(name, value);
    }
    match kind {
        AuthKind::None => Ok(request),
        AuthKind::Bearer => {
            let secret = secret
                .filter(|s| !s.is_empty())
                .ok_or_else(|| RelayError::new("source_secret_missing", 503, false))?;
            match &profile.auth {
                AuthPlacement::Bearer => {
                    Ok(request.header(header::AUTHORIZATION, bearer_value(secret)?))
                }
                AuthPlacement::Header(name) => {
                    let name = header::HeaderName::from_bytes(name.as_bytes())
                        .map_err(|_| RelayError::new("invalid_plugin_profile", 500, false))?;
                    if secret.is_empty()
                        || secret.len() > 8192
                        || !secret.bytes().all(|b| b.is_ascii_graphic())
                    {
                        return Err(RelayError::new("source_secret_invalid", 400, false));
                    }
                    let mut value = header::HeaderValue::from_str(secret)
                        .map_err(|_| RelayError::new("source_secret_invalid", 400, false))?;
                    value.set_sensitive(true);
                    Ok(request.header(name, value))
                }
                // A pasted browser session. The value is a cookie transcript, so
                // spaces and semicolons are legitimate here — the `Header` arm
                // above refuses them precisely because a *token* must not carry
                // them. The checks that matter still apply: it must be valid
                // header text, bounded, and marked sensitive so it never appears
                // in a log.
                AuthPlacement::Cookie => {
                    if secret.len() > MAX_COOKIE_BYTES {
                        return Err(RelayError::new("source_secret_invalid", 400, false));
                    }
                    // A pasted cookie with a line break would split the header
                    // and let the rest be interpreted as new headers. Expressed as
                    // numeric byte codes so no escaping layer can turn them back
                    // into real control characters in this source file.
                    if secret.bytes().any(|b| b == 13 || b == 10 || b == 0) {
                        return Err(RelayError::new("source_secret_invalid", 400, false));
                    }
                    let mut value = header::HeaderValue::from_str(secret)
                        .map_err(|_| RelayError::new("source_secret_invalid", 400, false))?;
                    value.set_sensitive(true);
                    Ok(request.header(header::COOKIE, value))
                }
                // Basic auth: the credential is a `key:secret` pair, base64'd.
                // A value without a colon is accepted as a bare key with an
                // empty secret, which is what the Basic scheme allows and what
                // one deployment shape issues.
                AuthPlacement::Basic => {
                    if secret.len() > MAX_COOKIE_BYTES
                        || secret.bytes().any(|b| b == 13 || b == 10 || b == 0)
                    {
                        return Err(RelayError::new("source_secret_invalid", 400, false));
                    }
                    let encoded = {
                        use base64::{engine::general_purpose::STANDARD, Engine};
                        STANDARD.encode(secret.as_bytes())
                    };
                    let mut value = header::HeaderValue::from_str(&format!("Basic {encoded}"))
                        .map_err(|_| RelayError::new("source_secret_invalid", 400, false))?;
                    value.set_sensitive(true);
                    Ok(request.header(header::AUTHORIZATION, value))
                }
                // The profile may suppress a credential, but it can never add one
                // to a source that declares none, and it can never downgrade to
                // sending the secret in a query string or body.
                AuthPlacement::None => Ok(request),
            }
        }
    }
}

/// Validate the entire supported transport contract before routing or networking.
/// Limits count UTF-8/wire bytes, not characters. Tool results must answer pending
/// assistant calls exactly once before any subsequent non-tool message. A final
/// assistant tool-call message is allowed (the gateway never follows it up).
pub fn validate_request(request: &CanonicalRequest) -> Result<(), RelayError> {
    use gateway_domain::{ToolChoice, ToolChoiceMode};
    use std::collections::{HashMap, HashSet};
    let invalid = || RelayError::new("invalid_request", 400, false);
    if request.model.trim().is_empty()
        || request.model.len() > 400
        || request.messages.is_empty()
        || request.messages.len() > 256
        || request.max_tokens == Some(0)
        || request
            .temperature
            .is_some_and(|v| !v.is_finite() || !(0.0..=2.0).contains(&v))
    {
        return Err(invalid());
    }
    let mut definitions = HashSet::new();
    if let Some(tools) = &request.tools {
        if tools.is_empty() || tools.len() > MAX_TOOL_DEFINITIONS {
            return Err(invalid());
        }
        for tool in tools {
            let function = &tool.function;
            if !valid_tool_name(&function.name) || !definitions.insert(function.name.as_str()) {
                return Err(invalid());
            }
            if let Some(parameters) = &function.parameters {
                if serde_json::to_vec(parameters).map_err(|_| invalid())?.len()
                    > MAX_TOOL_SCHEMA_BYTES
                {
                    return Err(invalid());
                }
            }
        }
    }
    match &request.tool_choice {
        Some(ToolChoice::Named(choice)) if !definitions.contains(choice.function.name.as_str()) => {
            return Err(invalid())
        }
        Some(ToolChoice::Mode(ToolChoiceMode::Auto | ToolChoiceMode::Required))
            if definitions.is_empty() =>
        {
            return Err(invalid())
        }
        _ => {}
    }
    let mut pending = HashMap::new();
    let mut ids = HashSet::new();
    let mut total_calls = 0usize;
    for message in &request.messages {
        if message
            .name
            .as_ref()
            .is_some_and(|name| !valid_tool_name(name))
        {
            return Err(invalid());
        }
        if message.role == "tool" {
            if message.content.as_str().is_none()
                || message.tool_calls.is_some()
                || message.name.is_some()
            {
                return Err(invalid());
            }
            let id = message
                .tool_call_id
                .as_deref()
                .filter(|id| valid_tool_id(id))
                .ok_or_else(invalid)?;
            if pending.remove(id).is_none() {
                return Err(invalid());
            }
            continue;
        }
        if !pending.is_empty() || message.tool_call_id.is_some() {
            return Err(invalid());
        }
        match message.role.as_str() {
            // A system or developer turn is text; some platforms accept an array
            // of text parts there, but none of the three entry protocols does, so
            // accepting one here would invent a shape.
            "system" | "developer" => {
                if message.content.as_str().is_none() || message.tool_calls.is_some() {
                    return Err(invalid());
                }
            }
            // Only a user turn may carry parts: an assistant turn answers, and a
            // tool result is text. This is the same rule the three protocols
            // apply, and validating it here keeps a malformed request from
            // reaching an adapter that would silently drop the images.
            "user" => {
                if message.tool_calls.is_some() {
                    return Err(invalid());
                }
                match &message.content {
                    gateway_domain::MessageContent::Text(_) => {}
                    gateway_domain::MessageContent::Parts(parts) => valid_parts(parts)?,
                    _ => return Err(invalid()),
                }
            }
            "assistant" => {
                if let Some(calls) = &message.tool_calls {
                    if calls.is_empty() || calls.len() > MAX_TOOL_CALLS {
                        return Err(invalid());
                    }
                    total_calls += calls.len();
                    if total_calls > MAX_TOOL_CALLS {
                        return Err(invalid());
                    }
                    for call in calls {
                        if !valid_tool_id(&call.id)
                            || !valid_tool_name(&call.function.name)
                            || call.function.arguments.len() > MAX_TOOL_ARGUMENT_BYTES
                            || !ids.insert(call.id.as_str())
                        {
                            return Err(invalid());
                        }
                        pending.insert(call.id.as_str(), ());
                    }
                } else if message.content.as_str().is_none() {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
    }
    if !pending.is_empty()
        && !request
            .messages
            .last()
            .is_some_and(|message| message.role == "assistant" && message.tool_calls.is_some())
    {
        return Err(invalid());
    }
    // Serialization includes schemas, descriptions, IDs, argument escaping and
    // all message text; none can bypass the aggregate bound.
    if serde_json::to_vec(request).map_err(|_| invalid())?.len() > MAX_REQUEST_BYTES {
        return Err(invalid());
    }
    Ok(())
}

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn valid_tool_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// One message may carry this many parts, and one request this many images.
///
/// The numbers are the protocols' practical envelope: an image part is inline or
/// a URL, and the body limit already caps the total. A cap exists so a request
/// cannot turn into thousands of tiny parts that every adapter then has to walk.
const MAX_CONTENT_PARTS: usize = 32;
const MAX_IMAGES_PER_REQUEST: usize = 16;
const MAX_CONTENT_TEXT_BYTES: usize = 1024 * 1024;
/// A data URL is inline in the request body, so this is close to the body limit
/// rather than a size the gateway would ever fetch.
const MAX_IMAGE_URL_BYTES: usize = 6 * 1024 * 1024;

/// Validate the parts of one `user` turn.
///
/// The gateway passes an image through — it never fetches a remote URL, decodes
/// a base64 payload or writes anything to disk. What it does check is that the
/// value is a shape an upstream will accept, so the caller gets a gateway error
/// naming the part instead of an upstream 400 about a field it never received.
fn valid_parts(parts: &[gateway_domain::ContentPart]) -> Result<(), RelayError> {
    let invalid = || RelayError::new("invalid_request", 400, false);
    if parts.is_empty() || parts.len() > MAX_CONTENT_PARTS {
        return Err(invalid());
    }
    let mut text_bytes = 0usize;
    let mut images = 0usize;
    for part in parts {
        match part {
            gateway_domain::ContentPart::Text(text) => {
                text_bytes += text.len();
                if text_bytes > MAX_CONTENT_TEXT_BYTES {
                    return Err(invalid());
                }
            }
            gateway_domain::ContentPart::Image { url, detail } => {
                images += 1;
                if detail
                    .as_deref()
                    .is_some_and(|detail| !matches!(detail, "auto" | "low" | "high"))
                {
                    return Err(invalid());
                }
                if url.len() > MAX_IMAGE_URL_BYTES {
                    return Err(invalid());
                }
                // https/http is passed to the vendor to fetch; data: is inline.
                // Any other scheme (file:, ftp:, a bare path) would ask an
                // upstream to read something outside the exchange.
                let acceptable = url.starts_with("https://")
                    || url.starts_with("http://")
                    || gateway_domain::ContentPart::is_data_image(url);
                if !acceptable {
                    return Err(invalid());
                }
            }
        }
    }
    if images > MAX_IMAGES_PER_REQUEST {
        return Err(invalid());
    }
    Ok(())
}

async fn check_status(response: Response) -> Result<Response, RelayError> {
    let status = response.status();
    if status.is_success() && status.as_u16() != 204 && status.as_u16() != 205 {
        return Ok(response);
    }
    // Consume only small, promptly arriving error bodies for connection reuse.
    // They are never logged, parsed as public messages, or returned to callers.
    let body = tokio::time::timeout(ERROR_BODY_TIMEOUT, read_bounded(response, MAX_ERROR_BYTES))
        .await
        .ok()
        .and_then(Result::ok);
    let error = match status.as_u16() {
        300..=399 => RelayError::new("upstream_redirect_blocked", 502, false),
        // A 401 whose body says the *model* is not served (and nothing of a
        // token/credential) is not a sign-in failure: the account is fine, the
        // plan just doesn't carry this model (magpie modelOnly401). Keep the
        // sign-in and rest the account briefly instead of marking it invalid.
        401 if body.as_deref().is_some_and(model_only_401) => {
            RelayError::new("upstream_model_unserved", 502, false)
        }
        // 403 is a permission refusal on a working credential: retrying or
        // refreshing would hide a real access problem, so it stays distinct.
        401 => RelayError::new("upstream_authentication_failed", 502, false),
        403 => RelayError::new("upstream_forbidden", 502, false),
        // An HTTP-level timeout means the upstream answered: reachability was
        // proven, unlike a transport timeout where nothing came back.
        408 | 504 => RelayError::new("upstream_response_timeout", 504, true),
        429 => RelayError::new("upstream_rate_limited", 429, true),
        400..=499 => RelayError::new("upstream_request_rejected", status.as_u16(), false),
        500..=599 => RelayError::new("upstream_unavailable", 502, true),
        _ => RelayError::invalid_response(),
    };
    #[cfg(debug_assertions)]
    eprintln!(
        "[upstream-reject] status={} code={}",
        status.as_u16(),
        error.code
    );
    Err(error)
}

/// Whether a 401 body is about the *model* rather than the credential (magpie
/// modelOnly401): it names the model as unserved and says nothing of a token,
/// key, credential, session or sign-in. Only the first 64KB is read. Such a 401
/// keeps the sign-in; the account is rested briefly and the next one is tried.
fn model_only_401(body: &[u8]) -> bool {
    let text = String::from_utf8_lossy(&body[..body.len().min(65_536)]).to_lowercase();
    const UNSERVED: &[&str] = &[
        "not available to you",
        "not available for your",
        "model is not available",
        "model not available",
        "does not have access",
        "doesn't have access",
        "not entitled",
        "model_not_found",
        "model not found",
        "does not exist",
        "not supported for your",
        "not included in your",
        "upgrade your plan",
        "not part of your",
    ];
    const SIGNIN: &[&str] = &[
        "token",
        "key",
        "credential",
        "session",
        "sign-in",
        "signin",
        "unauthorized",
        "api key",
        "apikey",
        "auth",
    ];
    UNSERVED.iter().any(|w| text.contains(w)) && !SIGNIN.iter().any(|w| text.contains(w))
}

async fn read_bounded(mut response: Response, limit: usize) -> Result<Vec<u8>, RelayError> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(RelayError::new("upstream_response_too_large", 502, false));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(body_read_error)? {
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(RelayError::new("upstream_response_too_large", 502, false));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// A body-read failure happens *after* the upstream answered, so the endpoint
/// was proven reachable. Reporting it as a transport failure would flip the
/// probe to "unreachable" even though response headers arrived.
fn body_read_error(error: reqwest::Error) -> RelayError {
    if error.is_timeout() {
        RelayError::new("upstream_body_timeout", 504, true)
    } else {
        RelayError::new("upstream_body_read_failed", 502, true)
    }
}

/// An upstream error envelope must not become a completion, even with HTTP 200.
pub fn inspect_error(value: &Value) -> Result<(), RelayError> {
    if !value.is_object() {
        return Err(RelayError::invalid_response());
    }
    let Some(error) = value.get("error").filter(|error| !error.is_null()) else {
        return Ok(());
    };
    // Match only known upstream codes; arbitrary provider text stays private.
    let code = error
        .get("code")
        .and_then(Value::as_str)
        .or_else(|| error.get("type").and_then(Value::as_str));
    Err(match code {
        Some("rate_limit_exceeded" | "rate_limit_error") => {
            RelayError::new("upstream_rate_limited", 429, true)
        }
        Some("insufficient_quota") => RelayError::new("upstream_quota_exceeded", 429, false),
        Some("invalid_api_key" | "authentication_error" | "permission_denied") => {
            RelayError::new("upstream_authentication_failed", 502, false)
        }
        Some("invalid_request_error" | "context_length_exceeded") => {
            RelayError::new("upstream_request_rejected", 400, false)
        }
        Some("server_error" | "api_error" | "overloaded_error") => {
            RelayError::new("upstream_unavailable", 502, true)
        }
        _ => RelayError::new("upstream_error", 502, false),
    })
}

/// Detect OpenAI error envelopes even with HTTP 200, and reject non-chat JSON.
/// Both non-streaming completions and streaming delta/usage-only chunks are
/// accepted; this intentionally does not require a `message` member.
pub fn inspect_chat_json(value: &Value) -> Result<(), RelayError> {
    inspect_error(value)?;
    let choices = value
        .get("choices")
        .and_then(Value::as_array)
        .ok_or_else(RelayError::invalid_response)?;
    for choice in choices {
        // finish_reason is either absent, null, an empty string ("not finished
        // yet" — some relays send it on every non-final frame) or a non-empty
        // reason. Only non-string non-null values are malformed.
        if !choice.is_object()
            || choice
                .get("finish_reason")
                .is_some_and(|v| !v.is_null() && !v.is_string())
        {
            return Err(RelayError::invalid_response());
        }
        if let Some(message) = choice.get("message") {
            inspect_message(message)?;
        } else if let Some(delta) = choice.get("delta") {
            inspect_delta(delta)?;
        } else if !choice.get("finish_reason").is_some_and(Value::is_string) {
            return Err(RelayError::invalid_response());
        }
    }
    Ok(())
}

/// Read model ids out of a catalogue reply, in the nesting the platform uses.
///
/// One reader rather than one per caller: the sync handler, the adapter path and
/// the manifest path all end here, so a platform's shape is described once. An
/// empty result is an error, never an empty list — a sync that stores nothing
/// looks identical to a sync that worked, and the operator has no way to tell.
fn catalog_models(
    value: &Value,
    shape: adapters::CatalogShape,
    tolerant: bool,
) -> Result<Vec<CatalogModel>, RelayError> {
    use adapters::CatalogShape;
    let entries: Vec<&Value> = match shape {
        CatalogShape::OpenAiData => value
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(RelayError::invalid_response)?
            .iter()
            .collect(),
        CatalogShape::EnterpriseArray => match value.get("data") {
            Some(Value::Array(items)) => items.iter().collect(),
            _ => return Err(RelayError::invalid_response()),
        },
        CatalogShape::WorkBuddyModels => value
            .pointer("/data/models")
            .and_then(Value::as_array)
            .ok_or_else(RelayError::invalid_response)?
            .iter()
            .collect(),
        CatalogShape::RaccoonCatalog => {
            let categories = value
                .pointer("/data/categories")
                .or_else(|| value.get("categories"))
                .and_then(Value::as_array)
                .ok_or_else(RelayError::invalid_response)?;
            categories
                .iter()
                .filter_map(|category| category.get("models").and_then(Value::as_array))
                .flatten()
                .collect()
        }
        CatalogShape::QoderChat => value
            .pointer("/data/chat")
            .or_else(|| value.get("chat"))
            .and_then(Value::as_array)
            .ok_or_else(RelayError::invalid_response)?
            .iter()
            .collect(),
    };
    if entries.len() > MAX_MODELS {
        return Err(RelayError::new("upstream_response_too_large", 502, false));
    }
    // The OpenAI shape is a contract: every entry must carry an id, and a malformed
    // one is reported rather than dropped, because a silently shorter list looks
    // exactly like a successful sync. The platform catalogues are the opposite
    // case — they legitimately mix chat models with embedding, image and audio
    // entries, so a non-chat entry is expected and must be filtered, not refused.
    // Shape decides the default posture; a platform can relax it.
    //
    // The OpenAI shape is a contract: a malformed entry is reported rather than
    // dropped, because a silently shorter list is indistinguishable from a good
    // sync. Some platforms nevertheless answer a `data[]` array whose entries
    // carry the model name under a different key (display_name / name / upstreamKey)
    // — Agent2API keeps a 14-platform exemption list for exactly that reason, since
    // an id-only gate there rejects legitimate catalogues.
    //
    // `tolerant` is that escape hatch, expressed per call rather than as a hardcoded
    // platform list: the caller passes `true` for a provider whose manifest says its
    // ids are display names. A platform that needs it and does not set it fails
    // loudly (invalid response), which is the right direction — the alternative,
    // defaulting to lenient, hides genuinely broken replies.
    let strict = !tolerant
        && matches!(
            shape,
            CatalogShape::OpenAiData | CatalogShape::EnterpriseArray
        );
    let mut models: Vec<CatalogModel> = Vec::with_capacity(entries.len());
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entry in entries {
        // Qoder stores the protocol key separately from the display name; the
        // display name is what the official client sends and what the adapter
        // resolves back to a key, so it is the id here. Computed into an owned
        // string first so the borrow lives long enough for the dedup check.
        let qoder_id = matches!(shape, CatalogShape::QoderChat).then(|| {
            entry
                .get("display_name")
                .and_then(Value::as_str)
                .map(|name| name.split_whitespace().collect::<String>())
                .filter(|name| !name.is_empty())
        });
        let id: Option<&str> = match shape {
            // `name` is the id in the Xiaohuanxiong catalogue; `id` is absent there.
            CatalogShape::RaccoonCatalog => entry.get("name").and_then(Value::as_str),
            CatalogShape::QoderChat => qoder_id.as_ref().and_then(|name| name.as_deref()),
            _ => entry.get("id").and_then(Value::as_str),
        };
        let Some(id) = id else {
            if strict {
                return Err(RelayError::invalid_response());
            }
            continue;
        };
        // A platform catalogue mixes capabilities, and a model that cannot serve a
        // chat call is not a model this gateway can offer. The rules are the
        // reference implementation's measured set (workbuddy2api
        // upstream_compat.is_non_chat_model), not a guess: those ids answer
        // `code=11102` when selected for chat, and the image/video ones belong to
        // separate generation endpoints.
        if matches!(shape, CatalogShape::WorkBuddyModels) && !vends_chat(entry, id) {
            continue;
        }
        if id.trim().is_empty() || id.len() > 400 {
            if strict {
                return Err(RelayError::invalid_response());
            }
            continue;
        }
        // A catalogue can list the same id twice (WorkBuddy lists models under
        // both `models` and their agents); a duplicate would otherwise inflate the
        // stored list and every later diff.
        if seen.insert(id.to_owned()) {
            models.push(CatalogModel {
                id: id.to_owned(),
                raw: entry.clone(),
            });
        }
    }
    if models.is_empty() {
        return Err(RelayError::invalid_response());
    }
    Ok(models)
}

/// Id-only view retained for the catalogue parser's own tests.
#[cfg(test)]
fn catalog_ids(
    value: &Value,
    shape: adapters::CatalogShape,
    tolerant: bool,
) -> Result<Vec<String>, RelayError> {
    Ok(catalog_models(value, shape, tolerant)?
        .into_iter()
        .map(|model| model.id)
        .collect())
}

/// Whether a catalogue entry can serve a chat completion.
///
/// The exclusion rules come from the reference implementation's measurements
/// (workbuddy2api `upstream_compat.is_non_chat_model`): ids under `nes-`,
/// `completion-` and `codewise-` are embedding, completion and code-specialised
/// models that answer `code=11102` when selected for chat; a `maxOutputTokens` of
/// 256 or less marks a tiny non-chat model; a `text-to-image` tag marks image
/// generation, which has its own endpoint. Filtering here rather than showing them
/// keeps the model list honest — every name in it is one the operator can call.
fn vends_chat(entry: &Value, id: &str) -> bool {
    const NON_CHAT_PREFIXES: [&str; 3] = ["nes-", "completion-", "codewise-"];
    let lowered = id.trim().to_ascii_lowercase();
    if NON_CHAT_PREFIXES
        .iter()
        .any(|prefix| lowered.starts_with(prefix))
    {
        return false;
    }
    // Field names differ per generation of the catalogue; both spellings are in use.
    let max_output = entry
        .get("maxOutputTokens")
        .or_else(|| entry.get("max_output_tokens"))
        .and_then(Value::as_u64);
    if max_output.is_some_and(|tokens| tokens <= 256) {
        return false;
    }
    let tagged_non_chat = entry
        .get("tags")
        .and_then(Value::as_array)
        .is_some_and(|tags| {
            tags.iter().filter_map(Value::as_str).any(|tag| {
                tag.eq_ignore_ascii_case("text-to-image")
                    || tag.eq_ignore_ascii_case("text-to-video")
            })
        });
    if tagged_non_chat {
        return false;
    }
    // Generation models must also go when the entry carries no tags at all:
    // `hunyuan-image-alpha-edit` arrives as a bare entry, and a chat request for it
    // cannot work. Matching a whole name segment keeps this from catching a chat
    // model that merely contains the word.
    !lowered
        .split(['-', '_', '/'])
        .any(|segment| matches!(segment, "image" | "video" | "tts"))
}

/// Read a dotted JSON path, returning an owned string.
fn json_path(value: &Value, path: &str) -> Option<String> {
    let mut cursor = value;
    for segment in path.split('.') {
        cursor = cursor.get(segment)?;
    }
    cursor.as_str().map(str::to_owned)
}

/// Whether an adapter is the one with this id.
///
/// Used only to pick the signing path for platforms whose header group cannot be
/// expressed by the declarative scheme. Kept as a comparison against the adapter's
/// own id rather than a match on the source, so an adapter that renames itself
/// fails loudly at build time instead of silently losing its signature.
fn adapter_id_is(adapter: &'static dyn adapters::PlatformAdapter, id: &str) -> bool {
    adapter.id() == id
}

/// Require a complete non-streaming assistant response (not a delta or usage-only
/// frame). Tool-only, text-only and mixed responses retain their upstream shape.
pub fn inspect_chat_completion(value: &Value) -> Result<(), RelayError> {
    inspect_chat_json(value)?;
    let choices = value["choices"]
        .as_array()
        .ok_or_else(RelayError::invalid_response)?;
    if choices.is_empty() {
        return Err(RelayError::invalid_response());
    }
    for choice in choices {
        inspect_message(
            choice
                .get("message")
                .ok_or_else(RelayError::invalid_response)?,
        )?;
    }
    Ok(())
}

fn inspect_message(message: &Value) -> Result<(), RelayError> {
    if !message.is_object()
        || message["role"] != "assistant"
        // An explicit null is "the vendor has no such field" and is common in
        // OpenAI-compatible replies (Cloudflare sends `function_call: null`);
        // only a real legacy call object is refused.
        || message
            .get("function_call")
            .is_some_and(|value| !value.is_null())
    {
        return Err(RelayError::invalid_response());
    }
    let text = match message.get("content") {
        None | Some(Value::Null) => false,
        Some(Value::String(_)) => true,
        _ => return Err(RelayError::invalid_response()),
    };
    if let Some(calls) = message.get("tool_calls").filter(|value| !value.is_null()) {
        let calls = calls
            .as_array()
            .filter(|calls| !calls.is_empty() && calls.len() <= MAX_TOOL_CALLS)
            .ok_or_else(RelayError::invalid_response)?;
        let mut ids = std::collections::HashSet::new();
        for call in calls {
            if call["type"] != "function"
                || !call["id"]
                    .as_str()
                    .is_some_and(|id| valid_tool_id(id) && ids.insert(id))
                || !call["function"]["name"]
                    .as_str()
                    .is_some_and(valid_tool_name)
                || !call["function"]["arguments"]
                    .as_str()
                    .is_some_and(|args| args.len() <= MAX_TOOL_ARGUMENT_BYTES)
            {
                return Err(RelayError::invalid_response());
            }
        }
    } else if !text {
        return Err(RelayError::invalid_response());
    }
    Ok(())
}

/// Whether a `function_call` value actually names a function, as opposed to
/// being a placeholder (`null`, or `{}` / `{"name":"","arguments":""}`) that
/// some relays emit on every frame.
fn is_real_legacy_call(call: &Value) -> bool {
    match call {
        Value::Null => false,
        Value::Object(map) => {
            let name_empty = map
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty);
            let args_empty = map
                .get("arguments")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty);
            !(name_empty && args_empty)
        }
        // Any other shape is not the legacy object this gateway rejects; treat
        // it as present so the frame fails closed.
        _ => true,
    }
}

fn inspect_delta(delta: &Value) -> Result<(), RelayError> {
    // `function_call` is the deprecated field this gateway does not transport.
    // Some OpenAI-compatible relays, however, emit it on every frame as a
    // placeholder: `null`, or an object with an empty name and empty arguments.
    // A placeholder carries no call, so only a value that actually names a
    // function is refused.
    if !delta.is_object()
        || delta.get("function_call").is_some_and(is_real_legacy_call)
        || delta.get("role").is_some_and(|role| role != "assistant")
        || delta
            .get("content")
            .is_some_and(|content| !content.is_null() && !content.is_string())
    {
        return Err(RelayError::invalid_response());
    }
    if let Some(calls) = delta.get("tool_calls") {
        let calls = calls
            .as_array()
            .filter(|calls| calls.len() <= MAX_TOOL_CALLS)
            .ok_or_else(RelayError::invalid_response)?;
        // An empty array means "no tool calls in this frame" — several relays
        // emit it on every text frame. It carries no call to validate.
        if calls.is_empty() {
            return Ok(());
        }
        let mut indices = std::collections::HashSet::new();
        for call in calls {
            if !call.is_object()
                || !call["index"]
                    .as_u64()
                    .is_some_and(|i| i < MAX_TOOL_CALLS as u64 && indices.insert(i))
                || call.get("type").is_some_and(|kind| kind != "function")
                || call
                    .get("id")
                    .is_some_and(|id| !id.as_str().is_some_and(valid_tool_id))
            {
                return Err(RelayError::invalid_response());
            }
            if let Some(function) = call.get("function") {
                if !function.is_object()
                    || function.get("name").is_some_and(|name| {
                        !name
                            .as_str()
                            .is_some_and(|s| s.is_empty() || valid_tool_name(s))
                    })
                    || function.get("arguments").is_some_and(|args| {
                        !args
                            .as_str()
                            .is_some_and(|s| s.len() <= MAX_TOOL_ARGUMENT_BYTES)
                    })
                {
                    return Err(RelayError::invalid_response());
                }
            }
        }
    }
    Ok(())
}

/// Extract reported Chat Completions token counters, without inventing usage or
/// deriving totals from partial data. Negative, fractional and missing values
/// remain `None`.
///
/// `prompt_tokens_details.cached_tokens` is the cache hit count. When it is
/// present, `prompt_tokens` includes it — the flag says so, so an aggregate can
/// divide by the real prompt size instead of double-counting.
///
/// `completion_tokens_details.reasoning_tokens` is the thinking share of
/// `completion_tokens` (o-series, DeepSeek-R1, and the Responses API under
/// `output_tokens_details`). It is a *part* of the output count, never an extra
/// one, so it is stored beside `output_tokens` rather than added to it.
pub fn usage_from_openai(value: &Value) -> Usage {
    let usage = &value["usage"];
    let cached = usage
        .get("prompt_tokens_details")
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64);
    let details = usage
        .get("completion_tokens_details")
        .or_else(|| usage.get("output_tokens_details"));
    let reasoning = details
        .and_then(|details| details.get("reasoning_tokens"))
        .and_then(Value::as_u64);
    Usage {
        input_tokens: usage.get("prompt_tokens").and_then(Value::as_u64),
        output_tokens: usage.get("completion_tokens").and_then(Value::as_u64),
        total_tokens: usage.get("total_tokens").and_then(Value::as_u64),
        cache_read_tokens: cached,
        cache_write_tokens: None,
        prompt_includes_cache: cached.is_some(),
        reasoning_tokens: reasoning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::ChatMessage;
    use serde_json::json;

    /// Each platform's catalogue is nested differently. The reader is one function
    /// because every path ends here, so the shapes are pinned in one place: a
    /// regression in any of them would otherwise show up as an empty model list,
    /// which looks like a successful sync.
    #[test]
    fn catalogue_shapes_are_read_from_their_own_nesting() {
        use adapters::CatalogShape;

        // The OpenAI shape is strict: a malformed entry is reported, not dropped,
        // because a silently shorter list is indistinguishable from a good sync.
        assert_eq!(
            catalog_ids(
                &json!({"data":[{"id":"a"},{"id":"b"}]}),
                CatalogShape::OpenAiData,
                false
            )
            .unwrap(),
            vec!["a", "b"]
        );
        assert!(catalog_ids(
            &json!({"data":[{"id":"a"},{"name":"no id"}]}),
            CatalogShape::OpenAiData,
            false
        )
        .is_err());

        // WorkBuddy: `data.models[]`, and non-chat entries are filtered rather than
        // refused — the platform catalogue legitimately carries them.
        assert_eq!(
            catalog_ids(
                &json!({"data":{"models":[{"id":"hy3"},{"name":"no id"},{"id":"glm-5.3"}]}}),
                CatalogShape::WorkBuddyModels,
                false
            )
            .unwrap(),
            vec!["hy3", "glm-5.3"]
        );

        // Enterprise: `data` is the array itself, and stays strict.
        assert_eq!(
            catalog_ids(
                &json!({"data":[{"id":"a"}]}),
                CatalogShape::EnterpriseArray,
                false
            )
            .unwrap(),
            vec!["a"]
        );
        assert!(catalog_ids(
            &json!({"data":[{"id":"a"},{"no":"id"}]}),
            CatalogShape::EnterpriseArray,
            false
        )
        .is_err());

        // Xiaohuanxiong nests under categories and uses `name` as the id.
        assert_eq!(
            catalog_ids(
                &json!({"data":{"categories":[
                    {"models":[{"name":"sn-glm-5-3"}]},
                    {"models":[{"name":"sn-kimi-k3"}]}
                ]}}),
                CatalogShape::RaccoonCatalog,
                false
            )
            .unwrap(),
            vec!["sn-glm-5-3", "sn-kimi-k3"]
        );

        // Tolerant mode: a platform whose catalogue names models by display name
        // accepts entries without `id` — the rest of the list still syncs instead of
        // the whole sync failing on one odd entry. Agent2API keeps a 14-platform
        // exemption list for this exact case; here it is a declared flag.
        assert_eq!(
            catalog_ids(
                &json!({"data":[{"id":"a"},{"name":"display only"}]}),
                CatalogShape::OpenAiData,
                true
            )
            .unwrap(),
            vec!["a"]
        );

        // Qoder: the id is the display name with whitespace removed, which is the
        // name the official client sends. `key` is not the model id.
        assert_eq!(
            catalog_ids(
                &json!({"chat":[{"key":"qmodel-preview","display_name":"Qwen 3.6 Plus"}]}),
                CatalogShape::QoderChat,
                false
            )
            .unwrap(),
            vec!["Qwen3.6Plus"]
        );

        // A duplicate id appears in real catalogues (the same model under both the
        // model list and its agent list); storing it twice would inflate every
        // later diff.
        assert_eq!(
            catalog_ids(
                &json!({"data":{"models":[{"id":"hy3"},{"id":"hy3"}]}}),
                CatalogShape::WorkBuddyModels,
                false
            )
            .unwrap(),
            vec!["hy3"]
        );

        // No models at all is an error in every shape: an empty list would look
        // like a sync that worked.
        for shape in [
            CatalogShape::OpenAiData,
            CatalogShape::EnterpriseArray,
            CatalogShape::WorkBuddyModels,
            CatalogShape::RaccoonCatalog,
            CatalogShape::QoderChat,
        ] {
            assert!(
                catalog_ids(&json!({}), shape, false).is_err(),
                "{shape:?} accepted a reply with no catalogue"
            );
        }
    }

    #[test]
    fn errors_do_not_expose_upstream_messages_or_urls() {
        let error = inspect_chat_json(&json!({"error":{"code":"secret-provider-code", "message":"Bearer secret https://private/"}})).unwrap_err();
        assert_eq!(error.code, "upstream_error");
        assert_eq!(error.to_string(), "relay request failed");
        assert!(!format!("{error:?}").contains("secret"));
        assert_eq!(
            inspect_chat_json(&json!({"error":{"type":"rate_limit_error"}}))
                .unwrap_err()
                .status,
            429
        );
        assert!(
            !inspect_chat_json(&json!({"error":{"code":"insufficient_quota"}}))
                .unwrap_err()
                .retryable
        );
    }

    #[test]
    fn accepts_chat_stream_and_usage_chunks_but_not_other_json() {
        for value in [
            json!({"choices":[{"message":{"role":"assistant","content":"ok"}}]}),
            json!({"choices":[{"message":{"role":"assistant","content":"ok","function_call":null,"tool_calls":null}}]}),
            json!({"choices":[{"delta":{"content":"ok"}}]}),
            json!({"choices":[], "usage":{"prompt_tokens":0}}),
        ] {
            assert!(inspect_chat_json(&value).is_ok());
        }
        for value in [
            json!(null),
            json!([]),
            json!({}),
            json!({"choices":[1]}),
            json!({"error":false,"choices":[]}),
            json!({"choices":[{"message":{"role":"assistant","content":"ok","function_call":{}}}]}),
        ] {
            assert!(inspect_chat_json(&value).is_err());
        }
    }

    #[test]
    fn usage_is_optional_exact_and_not_estimated() {
        let usage = usage_from_openai(
            &json!({"usage":{"prompt_tokens":0,"completion_tokens":7,"total_tokens":7}}),
        );
        assert_eq!(usage.input_tokens, Some(0));
        assert_eq!(usage.output_tokens, Some(7));
        assert_eq!(usage.total_tokens, Some(7));
        let usage =
            usage_from_openai(&json!({"usage":{"prompt_tokens":-1,"completion_tokens":1.5}}));
        assert!(
            usage.input_tokens.is_none()
                && usage.output_tokens.is_none()
                && usage.total_tokens.is_none()
        );
        assert!(usage_from_openai(&Value::Null).total_tokens.is_none());
    }

    #[test]
    fn cache_counters_are_reported_verbatim_and_the_convention_with_them() {
        // OpenAI: prompt_tokens includes the cached part, and the flag says so.
        let usage = usage_from_openai(&json!({
            "usage": {
                "prompt_tokens": 100,
                "completion_tokens": 10,
                "total_tokens": 110,
                "prompt_tokens_details": {"cached_tokens": 40}
            }
        }));
        assert_eq!(usage.input_tokens, Some(100));
        assert_eq!(usage.cache_read_tokens, Some(40));
        assert_eq!(usage.cache_write_tokens, None);
        assert!(usage.prompt_includes_cache);

        // A zero is a real report ("the cache missed"), not "unknown".
        let usage = usage_from_openai(&json!({
            "usage": {"prompt_tokens": 5, "prompt_tokens_details": {"cached_tokens": 0}}
        }));
        assert_eq!(usage.cache_read_tokens, Some(0));
        assert!(usage.prompt_includes_cache);

        // No cache details at all: nothing is invented and the flag stays off.
        let usage = usage_from_openai(&json!({"usage": {"prompt_tokens": 5}}));
        assert_eq!(usage.cache_read_tokens, None);
        assert!(!usage.prompt_includes_cache);
    }

    #[test]
    fn reasoning_tokens_are_read_as_a_part_of_output_not_an_extra_count() {
        // Chat Completions shape.
        let usage = usage_from_openai(&json!({
            "usage": {
                "prompt_tokens": 10, "completion_tokens": 30, "total_tokens": 40,
                "completion_tokens_details": {"reasoning_tokens": 12}
            }
        }));
        assert_eq!(usage.reasoning_tokens, Some(12));
        // The split never changes the output total: 12 of the 30 were thinking.
        assert_eq!(usage.output_tokens, Some(30));
        assert_eq!(usage.total_tokens, Some(40));

        // Responses API shape uses output_tokens_details for the same figure.
        let usage = usage_from_openai(&json!({
            "usage": {"input_tokens": 5, "output_tokens": 20,
                      "output_tokens_details": {"reasoning_tokens": 7}}
        }));
        assert_eq!(usage.reasoning_tokens, Some(7));

        // Silence is None, not zero: an o-family model that reports no split is
        // different from one that says the answer had no thinking.
        let usage = usage_from_openai(&json!({"usage": {"prompt_tokens": 1, "completion_tokens": 2}}));
        assert_eq!(usage.reasoning_tokens, None);
        let usage = usage_from_openai(&json!({
            "usage": {"completion_tokens": 2, "completion_tokens_details": {"reasoning_tokens": 0}}
        }));
        assert_eq!(usage.reasoning_tokens, Some(0));
    }

    #[test]
    fn unsupported_fields_and_non_text_messages_cannot_be_silently_dropped() {
        for extra in [
            "response_format",
            "functions",
            "function_call",
            "parallel_tool_calls",
            "top_p",
            "stop",
            "stream_options",
            "max_completion_tokens",
        ] {
            let mut value = json!({"model":"m","messages":[{"role":"user","content":"hi"}]});
            value[extra] = json!(true);
            assert!(
                serde_json::from_value::<CanonicalRequest>(value).is_err(),
                "{extra}"
            );
        }
        for message in [
            // A part kind with no canonical representation is a parse error, not
            // something to drop: the rest of the turn would answer a different
            // question.
            json!({"role":"user","content":[{"type":"audio","audio":{"data":"AAAA"}}]}),
            json!({"role":"user","content":[{"type":"text","text":"hi","extra":1}]}),
            json!({"role":"assistant","content":"hi","function_call":{}}),
            json!({"role":"user","content":"hi","unknown":"caller"}),
        ] {
            assert!(serde_json::from_value::<CanonicalRequest>(
                json!({"model":"m","messages":[message]})
            )
            .is_err());
        }
    }

    #[test]
    fn multipart_turns_are_validated_where_they_would_be_forwarded() {
        let ok = json!({"model":"m","messages":[{"role":"user","content":[
            {"type":"text","text":"what is this?"},
            {"type":"image_url","image_url":{"url":"data:image/png;base64,AAAA","detail":"low"}},
            {"type":"image_url","image_url":{"url":"https://example.invalid/cat.jpg"}}
        ]}]});
        assert!(check_request(ok), "a well-formed part turn is accepted");

        for content in [
            // Empty: nothing to answer.
            json!([]),
            // A scheme the vendor would have to fetch outside the exchange.
            json!([{"type":"image_url","image_url":{"url":"file:///etc/passwd"}}]),
            // Inline but not base64, so no upstream can read it as an image.
            json!([{"type":"image_url","image_url":{"url":"data:image/png,AAAA"}}]),
            // A hint outside the protocol's three values.
            json!([{"type":"image_url","image_url":{"url":"https://example.invalid/a.png","detail":"huge"}}]),
        ] {
            let value = json!({"model":"m","messages":[{"role":"user","content":content}]});
            assert!(!check_request(value.clone()), "{value} must be refused");
        }

        // Parts belong to a user turn only.
        let assistant = json!({"model":"m","messages":[{"role":"assistant","content":[
            {"type":"text","text":"hi"}
        ]}]});
        assert!(!check_request(assistant));
        let tool = json!({"model":"m","messages":[
            {"role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{"name":"f","arguments":"{}"}}]},
            {"role":"tool","tool_call_id":"c1","content":[{"type":"text","text":"ok"}]}
        ]});
        assert!(!check_request(tool));
    }

    fn tool_request() -> Value {
        json!({"model":"m","messages":[
            {"role":"user","name":"caller","content":"lookup"},
            {"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{ \"x\":1 }"}}]},
            {"role":"tool","tool_call_id":"call_1","content":"result"},
            {"role":"assistant","content":"done"}
        ],"tools":[{"type":"function","function":{"name":"lookup","parameters":{"type":"object"},"strict":true}}],
        "tool_choice":{"type":"function","function":{"name":"lookup"}}})
    }

    fn check_request(value: Value) -> bool {
        serde_json::from_value::<CanonicalRequest>(value)
            .is_ok_and(|request| validate_request(&request).is_ok())
    }

    #[test]
    fn validates_roles_choices_names_ids_and_tool_history_without_executing_arguments() {
        assert!(check_request(tool_request()));
        for choice in [json!("none"), json!("auto"), json!("required")] {
            let mut value = tool_request();
            value["tool_choice"] = choice;
            assert!(check_request(value));
        }
        for (pointer, bad) in [
            ("/messages/0/role", json!("function")),
            ("/messages/0/content", Value::Null),
            ("/messages/0/name", json!("bad name")),
            ("/messages/1/tool_calls/0/id", json!("bad id")),
            ("/messages/1/tool_calls/0/function/name", json!("bad.name")),
            ("/messages/1/tool_calls", json!([])),
            ("/messages/2/tool_call_id", json!("unknown")),
            ("/messages/2/content", Value::Null),
            ("/tools/0/function/name", json!("")),
            ("/tool_choice/function/name", json!("missing")),
        ] {
            let mut value = tool_request();
            *value.pointer_mut(pointer).unwrap() = bad;
            assert!(!check_request(value), "{pointer}");
        }
        for role in ["user", "system", "developer", "tool"] {
            let mut value = tool_request();
            value["messages"][1]["role"] = json!(role);
            assert!(!check_request(value));
        }
        let mut value = tool_request();
        value["messages"][0]["tool_call_id"] = json!("call_1");
        assert!(!check_request(value));
        let mut value = tool_request();
        value["messages"][2]["name"] = json!("lookup");
        assert!(!check_request(value));
        let mut value = tool_request();
        value["messages"].as_array_mut().unwrap().remove(2);
        assert!(!check_request(value)); // interrupted call/result sequence
        let mut value = tool_request();
        value["messages"].as_array_mut().unwrap().truncate(2);
        assert!(check_request(value)); // no gateway follow-up
        let mut value = tool_request();
        let result = value["messages"][2].clone();
        value["messages"].as_array_mut().unwrap().insert(3, result);
        assert!(!check_request(value)); // duplicate result
        let mut value = tool_request();
        let call = value["messages"][1]["tool_calls"][0].clone();
        value["messages"][1]["tool_calls"]
            .as_array_mut()
            .unwrap()
            .push(call);
        assert!(!check_request(value));
        let mut value = tool_request();
        let tool = value["tools"][0].clone();
        value["tools"].as_array_mut().unwrap().push(tool);
        assert!(!check_request(value));
        for choice in [
            json!("auto"),
            json!("required"),
            json!({"type":"function","function":{"name":"lookup"}}),
        ] {
            let mut value = tool_request();
            value.as_object_mut().unwrap().remove("tools");
            value["tool_choice"] = choice;
            assert!(!check_request(value));
        }
        // Multiple calls may be answered in any order, but not partially.
        let mut multi = tool_request();
        let mut second = multi["messages"][1]["tool_calls"][0].clone();
        second["id"] = json!("call_2");
        multi["messages"][1]["tool_calls"]
            .as_array_mut()
            .unwrap()
            .push(second);
        multi["messages"].as_array_mut().unwrap().truncate(3);
        assert!(!check_request(multi.clone()));
        multi["messages"]
            .as_array_mut()
            .unwrap()
            .push(json!({"role":"tool","tool_call_id":"call_2","content":"second"}));
        assert!(check_request(multi.clone()));
        multi["messages"].as_array_mut().unwrap().swap(2, 3);
        assert!(check_request(multi));
        // Arguments are an opaque string, not an execution/schema validation API.
        let mut value = tool_request();
        value["messages"][1]["tool_calls"][0]["function"]["arguments"] =
            json!("partial or invalid JSON");
        assert!(check_request(value));
    }

    #[test]
    fn enforces_tool_and_aggregate_byte_limits_including_escaped_arguments() {
        let mut value = tool_request();
        value["messages"][1]["tool_calls"][0]["function"]["arguments"] =
            json!("x".repeat(MAX_TOOL_ARGUMENT_BYTES));
        assert!(check_request(value.clone()));
        value["messages"][1]["tool_calls"][0]["function"]["arguments"] =
            json!("x".repeat(MAX_TOOL_ARGUMENT_BYTES + 1));
        assert!(!check_request(value));
        let mut value = tool_request();
        value["tools"][0]["function"]["parameters"] =
            json!({"x":"a".repeat(MAX_TOOL_SCHEMA_BYTES - 8)});
        assert!(check_request(value.clone()));
        value["tools"][0]["function"]["parameters"]["x"] = json!("a".repeat(MAX_TOOL_SCHEMA_BYTES));
        assert!(!check_request(value));
        for count in [MAX_TOOL_DEFINITIONS, MAX_TOOL_DEFINITIONS + 1] {
            let mut value = tool_request();
            value["tools"] = json!((0..count)
                .map(|i| json!({"type":"function","function":{"name":format!("f_{i}")}}))
                .collect::<Vec<_>>());
            value["tool_choice"] = json!("auto");
            assert_eq!(check_request(value), count == MAX_TOOL_DEFINITIONS);
        }
        for count in [MAX_TOOL_CALLS, MAX_TOOL_CALLS + 1] {
            let mut value = tool_request();
            value["messages"].as_array_mut().unwrap().truncate(2);
            value["messages"][1]["tool_calls"] = json!((0..count).map(|i| json!({"id":format!("c_{i}"),"type":"function","function":{"name":"lookup","arguments":"{}"}})).collect::<Vec<_>>());
            assert_eq!(check_request(value), count == MAX_TOOL_CALLS);
        }
        let mut value = tool_request();
        value["tools"][0]["function"]["description"] = json!("x".repeat(MAX_REQUEST_BYTES));
        assert!(!check_request(value));
        let mut request: CanonicalRequest = serde_json::from_value(tool_request()).unwrap();
        let size = serde_json::to_vec(&request).unwrap().len();
        request.messages[0].content = "x".repeat(MAX_REQUEST_BYTES - size + "lookup".len()).into();
        assert_eq!(
            serde_json::to_vec(&request).unwrap().len(),
            MAX_REQUEST_BYTES
        );
        assert!(validate_request(&request).is_ok());
        request.messages[0].content =
            format!("{}x", request.messages[0].content.as_str().unwrap()).into();
        assert!(validate_request(&request).is_err());
    }

    #[test]
    fn inspects_tool_only_mixed_completions_and_partial_tool_deltas() {
        let call = json!({"id":"c","type":"function","function":{"name":"f","arguments":"{}"},"provider_extra":true});
        for content in [None, Some(Value::Null), Some(json!("checking"))] {
            let mut message = json!({"role":"assistant","tool_calls":[call.clone()]});
            if let Some(content) = content {
                message["content"] = content;
            }
            assert!(inspect_chat_completion(
                &json!({"choices":[{"message":message,"finish_reason":"tool_calls"}]})
            )
            .is_ok());
        }
        for delta in [
            json!({"role":"assistant","content":null}),
            json!({"tool_calls":[{"index":0,"id":"c","type":"function","function":{"name":"f","arguments":""}}]}),
            json!({"tool_calls":[{"index":0,"function":{"arguments":"{\"x\":"}}]}),
            json!({"content":"checking","tool_calls":[{"index":0,"function":{"arguments":"1}"}}]}),
            json!({}),
        ] {
            assert!(inspect_chat_json(&json!({"choices":[{"delta":delta}]})).is_ok());
        }
        assert!(
            inspect_chat_json(&json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}))
                .is_ok()
        );
        for message in [
            json!({"role":"assistant","content":null}),
            json!({"role":"assistant","tool_calls":[]}),
            json!({"role":"assistant","content":[],"tool_calls":[call.clone()]}),
            json!({"role":"assistant","tool_calls":[{"id":"c","type":"function","function":{"name":"f","arguments":{}}}]}),
            json!({"role":"assistant","tool_calls":[call.clone(),call]}),
        ] {
            assert!(inspect_chat_completion(&json!({"choices":[{"message":message}]})).is_err());
        }
        for delta in [
            json!({"tool_calls":null}),
            json!({"tool_calls":[{"index":-1}]}),
            json!({"tool_calls":[{"index":0,"function":{"arguments":{}}}]}),
            json!({"content":[]}),
        ] {
            assert!(inspect_chat_json(&json!({"choices":[{"delta":delta}]})).is_err());
        }
        assert!(inspect_chat_completion(&json!({"choices":[]})).is_err());
        assert!(inspect_chat_completion(&json!({"choices":[{"delta":{}}]})).is_err());
    }

    #[test]
    fn profile_field_collisions_are_judged_by_effective_names() {
        let fields = |mutate: &dyn Fn(&mut RequestFieldMap)| {
            let mut profile = TransportProfile::default();
            mutate(&mut profile.request_fields);
            validate_profile(&profile).map(|_| ()).map_err(|e| e.code)
        };
        let invalid = "invalid_plugin_profile".to_owned();
        assert_eq!(
            fields(&|f| f.model = Some("messages".into())),
            Err(invalid.clone())
        );
        assert_eq!(
            fields(&|f| f.messages = Some("model".into())),
            Err(invalid.clone())
        );
        assert_eq!(
            fields(&|f| {
                f.fixed.insert("model".into(), "demo".into());
            }),
            Err(invalid.clone())
        );
        assert_eq!(
            fields(&|f| {
                f.fixed.insert("messages".into(), "[]".into());
            }),
            Err(invalid.clone())
        );
        // Former canonical names free up once their slot moved away.
        fields(&|f| {
            f.model = Some("input".into());
            f.fixed.insert("model".into(), "demo".into());
        })
        .unwrap();
        // Renaming to a slot's own canonical name is a no-op, not a conflict.
        fields(&|f| f.messages = Some("messages".into())).unwrap();
    }

    #[test]
    fn default_profile_request_body_keeps_the_stock_serialization() {
        let message = || ChatMessage {
            role: "user".into(),
            content: "hi".into(),
            ..Default::default()
        };
        let request = CanonicalRequest {
            model: "m".into(),
            messages: vec![message()],
            stream: false,
            ..Default::default()
        };
        // Optional slots stay absent; stream is always present (false here);
        // the default map renames nothing and adds nothing.
        assert_eq!(
            request_body(&request, &RequestFieldMap::default()).unwrap(),
            json!({"model":"m","messages":[{"role":"user","content":"hi"}],"stream":false})
        );
        // The canonical Serialize derive must agree with the wire body: absent
        // optionals stay absent (never null) in both representations.
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({"model":"m","messages":[{"role":"user","content":"hi"}],"stream":false})
        );
        let populated = CanonicalRequest {
            model: "m".into(),
            messages: vec![message()],
            stream: true,
            max_tokens: Some(0),
            temperature: Some(2.0),
            ..Default::default()
        };
        assert_eq!(
            request_body(&populated, &RequestFieldMap::default()).unwrap(),
            json!({"model":"m","messages":[{"role":"user","content":"hi"}],
                "stream":true,"max_tokens":0,"temperature":2.0})
        );
        assert_eq!(
            serde_json::to_value(&populated).unwrap(),
            request_body(&populated, &RequestFieldMap::default()).unwrap()
        );
    }

    #[test]
    fn mapped_profile_renames_targets_and_never_lets_fixed_win() {
        let fields = RequestFieldMap {
            model: Some("input".into()),
            max_tokens: Some("budget".into()),
            fixed: [("vendor_mode".to_owned(), "on".to_owned())]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let request = CanonicalRequest {
            model: "m".into(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: "hi".into(),
                ..Default::default()
            }],
            stream: false,
            max_tokens: Some(16),
            temperature: None,
            ..Default::default()
        };
        assert_eq!(
            request_body(&request, &fields).unwrap(),
            json!({"input":"m","messages":[{"role":"user","content":"hi"}],
                "stream":false,"budget":16,"vendor_mode":"on"})
        );
    }

    #[test]
    fn typed_requests_reject_unsupported_roles_and_nonfinite_sampling() {
        let mut request = CanonicalRequest {
            model: "m".into(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: "hi".into(),
                ..Default::default()
            }],
            stream: false,
            max_tokens: None,
            temperature: Some(0.0),
            ..Default::default()
        };
        assert!(validate_request(&request).is_ok());
        for temperature in [f32::NAN, f32::INFINITY, -0.1, 2.1] {
            request.temperature = Some(temperature);
            assert_eq!(
                validate_request(&request).unwrap_err().code,
                "invalid_request"
            );
        }
        request.temperature = None;
        request.messages[0].role = "tool".into();
        assert!(validate_request(&request).is_err());
    }

    #[test]
    fn a_conversation_id_is_stable_across_turns_and_differs_between_conversations() {
        // The whole point: the id must not change as a conversation grows, or the
        // upstream's prompt cache misses on every turn and costs several times
        // more. It must also not be shared between conversations, or two
        // different chats would collide in the same cache bucket.
        let opening = json!([
            {"role": "system", "content": "you are terse"},
            {"role": "user", "content": "first question"}
        ]);
        let second_turn = json!([
            {"role": "system", "content": "you are terse"},
            {"role": "user", "content": "first question"},
            {"role": "assistant", "content": "an answer"},
            {"role": "user", "content": "a follow-up"}
        ]);
        let wrap = |messages: &Value| json!({"messages": messages});
        let first = conversation_id(Some(&wrap(&opening))).unwrap();
        let later = conversation_id(Some(&wrap(&second_turn))).unwrap();
        assert_eq!(first, later, "the id must survive further turns");

        // A different opening is a different conversation.
        let other = json!([
            {"role": "system", "content": "you are terse"},
            {"role": "user", "content": "something else"}
        ]);
        assert_ne!(conversation_id(Some(&wrap(&other))).unwrap(), first);

        // A different system prompt is also a different conversation, because the
        // cacheable prefix differs.
        let other_system = json!([
            {"role": "system", "content": "you are verbose"},
            {"role": "user", "content": "first question"}
        ]);
        assert_ne!(conversation_id(Some(&wrap(&other_system))).unwrap(), first);

        // The shape is what the upstream expects.
        assert_eq!(first.len(), 36);
        assert_eq!(first.chars().filter(|c| *c == '-').count(), 4);
    }

    #[test]
    fn a_conversation_id_falls_back_instead_of_failing() {
        // A model-list probe has no body. Refusing it would break probing on a
        // source that otherwise works, so the placeholder resolves to the all-zero
        // id the reference implementation also uses.
        assert_eq!(
            conversation_id(None).unwrap(),
            "00000000-0000-0000-0000-000000000000"
        );
        assert_eq!(
            conversation_id(Some(&json!({"model": "m"}))).unwrap(),
            "00000000-0000-0000-0000-000000000000"
        );
    }

    #[test]
    fn placeholders_resolve_to_their_documented_shapes() {
        // Each placeholder has one job; mixing them up would produce a plausible
        // but wrong header, which the upstream answers with a client-check error.
        let body = json!([{"role": "user", "content": "hi"}]);
        assert_eq!(
            resolve_placeholder("${conversation_id}", None, Some(&json!({"messages": body})))
                .unwrap()
                .len(),
            36
        );
        assert_eq!(
            resolve_placeholder("${random:32}", None, None)
                .unwrap()
                .len(),
            32
        );
        assert!(resolve_placeholder("${random:32}", None, None)
            .unwrap()
            .chars()
            .all(|c| c.is_ascii_hexdigit()));
        // From the credential, so it is stable and not the credential itself.
        let hashed = resolve_placeholder("${secret_hash:16}", Some("secret"), None).unwrap();
        assert_eq!(hashed.len(), 16);
        assert!(!hashed.contains("secret"));
        // A missing credential is an error, not an empty header.
        assert!(resolve_placeholder("${secret_hash:16}", None, None).is_err());
        // A literal passes through unchanged.
        assert_eq!(
            resolve_placeholder("WorkBuddy", None, None).unwrap(),
            "WorkBuddy"
        );
    }

    #[test]
    fn a_named_credential_field_is_read_from_a_cookie_transcript() {
        // MiMo needs one value from a three-part cookie in a query parameter.
        // Only that named field may be taken; no template or arbitrary expansion.
        let cookie = "serviceToken=st-1; userId=uid-2; xiaomichatbot_ph=ph-3";
        assert_eq!(
            credential_field(cookie, crate::adapters::CredentialField::Named("ph_token")).unwrap(),
            "ph-3"
        );
        // The snake_case spelling also works in a JSON credential.
        let json_cred = r#"{"service_token":"st","user_id":"uid","ph_token":"ph-9"}"#;
        assert_eq!(
            credential_field(
                json_cred,
                crate::adapters::CredentialField::Named("ph_token")
            )
            .unwrap(),
            "ph-9"
        );
        // A missing field is an error, not an empty parameter.
        assert!(
            credential_field("a=1", crate::adapters::CredentialField::Named("ph_token")).is_err()
        );
    }
}

#[cfg(test)]
mod model401_tests {
    use super::model_only_401;

    #[test]
    fn a_model_only_401_keeps_the_signin() {
        assert!(model_only_401(
            b"{\"error\":{\"message\":\"This model is not available to you\"}}"
        ));
        assert!(model_only_401(b"model_not_found: the model does not exist"));
        assert!(model_only_401(
            b"Your plan does not have access to this model"
        ));
    }

    #[test]
    fn a_credential_401_is_not_model_only() {
        assert!(!model_only_401(b"invalid token"));
        assert!(!model_only_401(b"Your API key is invalid"));
        assert!(!model_only_401(b"session expired, sign in again"));
        // Mentions both model and credential: conservative, treat as sign-in.
        assert!(!model_only_401(b"model not available: bad token"));
        assert!(!model_only_401(b""));
    }
}
