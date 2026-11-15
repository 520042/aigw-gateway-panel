//! Authorization flows for the generic OAuth2 connector.
//!
//! Two standard flows are implemented, each against an authorization /
//! device-authorization / token endpoint the **administrator names explicitly**:
//!
//! * `pkce` — RFC 7636 authorization code. The console shows the authorization
//!   URL; the provider redirects to a loopback callback the gateway itself
//!   serves, so no browser automation and no client secrets in the browser.
//! * `device_code` — RFC 8628. The console shows a user code and verification
//!   URI; the gateway polls the token endpoint.
//!
//! No platform is presumed: endpoints, scopes and client ids all come from the
//! operator. Pending state (PKCE verifier, device code) is held in memory only,
//! is single-use, and expires; nothing is written to the database until a token
//! is actually obtained.
use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use gateway_domain::{new_id, now_ms, StoredSubscriptionCredential, PLATFORM_OAUTH2};
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

/// A pending authorization attempt dies after this long.
const PENDING_TTL: Duration = Duration::from_secs(600);
/// Device-code polling interval and give-up point.
const DEVICE_POLL_INTERVAL: Duration = Duration::from_secs(5);
const DEVICE_MAX_WAIT: Duration = Duration::from_secs(600);
const CALLBACK_PATH: &str = "/api/v1/subscriptions/oauth/callback";

#[derive(Debug, Clone)]
pub struct PendingAuthorization {
    created: Instant,
    pub name: String,
    pub allow_private: bool,
    pub token_endpoint: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub scope: Option<String>,
    pub redirect_uri: String,
    /// PKCE code verifier (only for the authorization-code flow).
    pub code_verifier: Option<String>,
    /// Device authorization code (only for the device flow).
    pub device_code: Option<String>,
    pub kind: PendingKind,
    /// True for preset-platform flows whose code is pasted back by the user
    /// instead of being delivered to this gateway's own callback.
    pub manual_code: bool,
    /// Platform connector that started the flow, when it is a preset one.
    pub platform: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingKind {
    Pkce,
    Device,
}

/// In-memory pending-authorization store. Entries are single-use and expire;
/// the map is bounded so a stuck flow cannot grow it without limit.
#[derive(Default)]
pub struct AuthFlows {
    pending: Mutex<HashMap<String, PendingAuthorization>>,
}

const MAX_PENDING: usize = 64;

impl AuthFlows {
    async fn insert(&self, state: PendingAuthorization) -> Result<String, ApiError> {
        let id = new_id("oauth_");
        let mut pending = self.pending.lock().await;
        pending.retain(|_, entry| entry.created.elapsed() < PENDING_TTL);
        if pending.len() >= MAX_PENDING {
            return Err(ApiError::new(429, "TOO_MANY_PENDING_AUTHORIZATIONS"));
        }
        pending.insert(id.clone(), state);
        Ok(id)
    }

    async fn take(&self, id: &str) -> Option<PendingAuthorization> {
        let mut pending = self.pending.lock().await;
        let entry = pending.remove(id)?;
        // An expired attempt is indistinguishable from a missing one.
        (entry.created.elapsed() < PENDING_TTL).then_some(entry)
    }

    /// Atomically claim an attempt for a single consumer.
    ///
    /// This is the same as [`Self::take`], named separately at call sites so
    /// the intent is explicit: whoever claims an attempt owns the one network
    /// exchange it allows. A concurrent claim sees `None` and fails closed.
    async fn claim(&self, id: &str) -> Option<PendingAuthorization> {
        self.take(id).await
    }

    /// Put a claimed attempt back, preserving its original creation time so the
    /// TTL still counts from when the user started.
    async fn restore(&self, id: String, state: PendingAuthorization) {
        let mut pending = self.pending.lock().await;
        if state.created.elapsed() >= PENDING_TTL {
            return;
        }
        pending.insert(id, state);
    }
}

fn random_token(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buffer);
    URL_SAFE_NO_PAD.encode(buffer)
}

/// RFC 7636 S256: BASE64URL(SHA256(ASCII(verifier))).
fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn validate_endpoint(endpoint: &str, allow_private: bool) -> Result<(), ApiError> {
    gateway_relay::OpenAiRelay::validate_source(&gateway_contracts::SourceInput {
        name: "oauth-endpoint".into(),
        base_url: endpoint.to_owned(),
        auth_kind: gateway_domain::AuthKind::None,
        plugin_id: None,
        enabled: true,
        allow_private,
        models: vec![],
        secret: None,
        clear_secret: false,
        verification: None,
    })
    .map_err(|_| ApiError::new(400, "INVALID_OAUTH_ENDPOINT"))
}

// ----------------------------------------------------------- authorization --
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PkceStartInput {
    pub name: String,
    pub authorize_endpoint: String,
    pub token_endpoint: String,
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    /// Where the provider must send the browser back. Must be this gateway's
    /// own callback on a host the provider has registered.
    pub redirect_uri: String,
    #[serde(default)]
    pub allow_private: bool,
}

impl PkceStartInput {
    fn validate(&self) -> Result<(), ApiError> {
        let invalid = || ApiError::new(400, "INVALID_OAUTH_REQUEST");
        if self.name.trim().is_empty()
            || self.name.len() > 120
            || self.client_id.trim().is_empty()
            || self.client_id.len() > 256
            || self.client_secret.as_ref().is_some_and(|s| s.len() > 8192)
            || self.scope.as_ref().is_some_and(|s| s.len() > 512)
        {
            return Err(invalid());
        }
        validate_endpoint(&self.authorize_endpoint, self.allow_private)?;
        validate_endpoint(&self.token_endpoint, self.allow_private)?;
        validate_endpoint(&self.redirect_uri, self.allow_private)?;
        // The redirect must come back to this gateway's own callback path.
        if !self.redirect_uri.ends_with(CALLBACK_PATH) {
            return Err(ApiError::new(400, "REDIRECT_URI_NOT_CALLBACK"));
        }
        Ok(())
    }
}

/// Begin a preset-platform authorization (currently Claude Code).
///
/// Nothing is typed in by the operator: the connector supplies its own
/// authorize/token endpoints, client id, scopes and redirect. The flow is the
/// same PKCE engine as the generic connector, so the security properties
/// (verifier never leaves the host, single-use state, TTL) are identical.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetStartInput {
    /// Preset connector id, e.g. `claude_code`.
    pub platform: String,
    /// Account display name.
    pub name: String,
}

pub async fn preset_start(
    State(state): State<GatewayContext>,
    Json(input): Json<PresetStartInput>,
) -> Result<Json<Value>, ApiError> {
    let (authorize_url, token_url, redirect_uri, client_id, scope) = match input.platform.as_str() {
        gateway_domain::PLATFORM_CLAUDE_CODE => (
            gateway_domain::ClaudeCodeConnector::AUTHORIZE_URL,
            gateway_domain::ClaudeCodeConnector::TOKEN_URL,
            gateway_domain::ClaudeCodeConnector::REDIRECT_URI,
            gateway_domain::ClaudeCodeConnector::CLIENT_ID,
            gateway_domain::ClaudeCodeConnector::SCOPE,
        ),
        // A preset endpoint exists only for platforms this build ships; naming
        // anything else is a client error, not a silent fallback to generic.
        _ => return Err(ApiError::new(400, "PLATFORM_UNSUPPORTED")),
    };
    if input.name.trim().is_empty() || input.name.len() > 120 {
        return Err(ApiError::new(400, "INVALID_OAUTH_REQUEST"));
    }
    validate_endpoint(authorize_url, false)?;
    validate_endpoint(token_url, false)?;
    let verifier = random_token(48);
    let challenge = pkce_challenge(&verifier);
    let id = state
        .auth_flows
        .insert(PendingAuthorization {
            created: Instant::now(),
            name: input.name.trim().to_owned(),
            allow_private: false,
            token_endpoint: token_url.to_owned(),
            client_id: client_id.to_owned(),
            client_secret: None,
            scope: Some(scope.to_owned()),
            redirect_uri: redirect_uri.to_owned(),
            code_verifier: Some(verifier),
            device_code: None,
            kind: PendingKind::Pkce,
            // Preset flows use the provider's own callback page, so the code is
            // pasted back rather than landing on this gateway.
            manual_code: true,
            platform: Some(input.platform.clone()),
        })
        .await?;
    let mut url =
        url::Url::parse(authorize_url).map_err(|_| ApiError::new(400, "INVALID_OAUTH_ENDPOINT"))?;
    {
        let mut query = url.query_pairs_mut();
        // `code=true` makes the provider display the code instead of trying to
        // reach a redirect the operator's browser cannot serve.
        query.append_pair("code", "true");
        query.append_pair("client_id", client_id);
        query.append_pair("response_type", "code");
        query.append_pair("redirect_uri", redirect_uri);
        query.append_pair("scope", scope);
        query.append_pair("code_challenge", &challenge);
        query.append_pair("code_challenge_method", "S256");
        query.append_pair("state", &id);
    }
    Ok(Json(json!({
        "authorization_id": id,
        "authorization_url": url.to_string(),
        "expires_in": PENDING_TTL.as_secs(),
        "redirect_uri": redirect_uri,
        "manual_code": true,
    })))
}

/// Finish a preset-platform authorization with the code the user pasted back.
///
/// The provider renders the authorization code on its own callback page; the
/// user copies it (optionally `code#state`) into the console. The state inside
/// the pasted value must match the attempt, so a code from a different attempt
/// cannot be applied to this one.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetCodeInput {
    pub authorization_id: String,
    /// The pasted value, either `code` or `code#state`.
    pub code: String,
}

pub async fn preset_complete(
    State(state): State<GatewayContext>,
    Json(input): Json<PresetCodeInput>,
) -> Result<Json<Value>, ApiError> {
    if input.authorization_id.len() > 200 || input.code.trim().is_empty() || input.code.len() > 8192
    {
        return Err(ApiError::new(400, "INVALID_OAUTH_REQUEST"));
    }
    // Claim before the exchange: two concurrent submits must not both mint an
    // account from one attempt.
    let Some(pending) = state.auth_flows.claim(&input.authorization_id).await else {
        return Err(ApiError::new(410, "OAUTH_AUTHORIZATION_EXPIRED"));
    };
    if pending.kind != PendingKind::Pkce || !pending.manual_code {
        return Err(ApiError::new(400, "OAUTH_AUTHORIZATION_MISMATCH"));
    }
    let Some(verifier) = pending.code_verifier.clone() else {
        return Err(ApiError::new(400, "OAUTH_AUTHORIZATION_MISMATCH"));
    };
    // `code#state` is the shape the provider's page shows.
    let pasted = input.code.trim();
    let (code, pasted_state) = match pasted.split_once('#') {
        Some((code, state)) => (code, Some(state)),
        None => (pasted, None),
    };
    if let Some(state_value) = pasted_state {
        if state_value != input.authorization_id {
            return Err(ApiError::new(400, "OAUTH_STATE_MISMATCH"));
        }
    }
    let mut form = vec![
        ("code", code),
        ("grant_type", "authorization_code"),
        ("client_id", pending.client_id.as_str()),
        ("redirect_uri", pending.redirect_uri.as_str()),
        ("code_verifier", verifier.as_str()),
    ];
    if let Some(state_value) = pasted_state {
        form.push(("state", state_value));
    }
    let response = match state
        .relay
        .token_request_classified(&pending.token_endpoint, false, &form)
        .await
    {
        Ok(response) => response,
        Err(gateway_relay::OAuthFailure::Denied) => {
            return Err(ApiError::new(401, "OAUTH_CODE_REJECTED"));
        }
        Err(_) => return Err(ApiError::new(502, "OAUTH_TOKEN_ENDPOINT_FAILED")),
    };
    finish_authorization(&state, &pending, response).await?;
    Ok(Json(json!({"status": "authorized"})))
}

/// Begin a PKCE authorization: return the URL the operator must open.
pub async fn pkce_start(
    State(state): State<GatewayContext>,
    Json(input): Json<PkceStartInput>,
) -> Result<Json<Value>, ApiError> {
    input.validate()?;
    let verifier = random_token(48);
    let challenge = pkce_challenge(&verifier);
    let id = state
        .auth_flows
        .insert(PendingAuthorization {
            created: Instant::now(),
            name: input.name.trim().to_owned(),
            allow_private: input.allow_private,
            token_endpoint: input.token_endpoint.clone(),
            client_id: input.client_id.clone(),
            client_secret: input.client_secret.clone(),
            scope: input.scope.clone(),
            redirect_uri: input.redirect_uri.clone(),
            code_verifier: Some(verifier),
            device_code: None,
            kind: PendingKind::Pkce,
            manual_code: false,
            platform: None,
        })
        .await?;
    let mut url = url::Url::parse(&input.authorize_endpoint)
        .map_err(|_| ApiError::new(400, "INVALID_OAUTH_ENDPOINT"))?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("response_type", "code");
        query.append_pair("client_id", &input.client_id);
        query.append_pair("redirect_uri", &input.redirect_uri);
        query.append_pair("code_challenge", &challenge);
        query.append_pair("code_challenge_method", "S256");
        query.append_pair("state", &id);
        if let Some(scope) = input.scope.as_deref().filter(|s| !s.trim().is_empty()) {
            query.append_pair("scope", scope);
        }
    }
    Ok(Json(json!({
        "authorization_id": id,
        "authorization_url": url.to_string(),
        "expires_in": PENDING_TTL.as_secs(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct CallbackQuery {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

fn callback_page(success: bool, message: &str) -> Response {
    // Deliberately minimal and self-contained: no scripts, no external assets,
    // and the message is escaped — this page is served to a browser that just
    // came from a third-party provider.
    let escaped: String = message
        .chars()
        .map(|c| match c {
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '&' => "&amp;".to_string(),
            '"' => "&quot;".to_string(),
            other => other.to_string(),
        })
        .collect();
    let (title, detail) = if success {
        ("授权完成", "可以关闭此页面并回到控制台。")
    } else {
        ("授权失败", "请回到控制台重试。")
    };
    Html(format!(
        "<!doctype html><html lang=\"zh\"><head><meta charset=\"utf-8\">\
<title>{title}</title><style>body{{font-family:system-ui,sans-serif;margin:4rem auto;\
max-width:34rem;padding:0 1.5rem;line-height:1.6;color:#2b243c}}\
h1{{font-size:1.25rem}}code{{background:#f0ecf7;padding:.15rem .35rem;border-radius:.25rem}}</style>\
</head><body><h1>{title}</h1><p>{detail}</p><p><code>{escaped}</code></p></body></html>"
    ))
    .into_response()
}

/// Provider redirect target for the authorization-code flow.
pub async fn oauth_callback(
    State(state): State<GatewayContext>,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let state_id = match query.state.as_deref().filter(|s| !s.is_empty()) {
        Some(id) => id.to_owned(),
        None => {
            return (
                StatusCode::BAD_REQUEST,
                callback_page(false, "缺少 state 参数"),
            )
                .into_response()
        }
    };
    if let Some(error) = query.error.as_deref().filter(|e| !e.is_empty()) {
        // The provider refused (access_denied, invalid_scope, ...). Consume the
        // attempt so it cannot be replayed.
        let _ = state.auth_flows.take(&state_id).await;
        let detail = query.error_description.as_deref().unwrap_or(error);
        return (StatusCode::BAD_REQUEST, callback_page(false, detail)).into_response();
    }
    let Some(code) = query.code.as_deref().filter(|c| !c.is_empty()) else {
        return (
            StatusCode::BAD_REQUEST,
            callback_page(false, "缺少 code 参数"),
        )
            .into_response();
    };
    let Some(pending) = state.auth_flows.take(&state_id).await else {
        return (
            StatusCode::BAD_REQUEST,
            callback_page(false, "授权请求已过期，请重新开始"),
        )
            .into_response();
    };
    if pending.kind != PendingKind::Pkce {
        return (
            StatusCode::BAD_REQUEST,
            callback_page(false, "授权类型不匹配"),
        )
            .into_response();
    }
    let Some(verifier) = pending.code_verifier.clone() else {
        return (
            StatusCode::BAD_REQUEST,
            callback_page(false, "缺少 PKCE 校验值"),
        )
            .into_response();
    };
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", pending.redirect_uri.as_str()),
        ("client_id", pending.client_id.as_str()),
        ("code_verifier", verifier.as_str()),
    ];
    if let Some(secret) = pending.client_secret.as_deref() {
        form.push(("client_secret", secret));
    }
    let response = match state
        .relay
        .token_request(&pending.token_endpoint, pending.allow_private, &form)
        .await
    {
        Ok(response) => response,
        Err(error) => {
            let code = match error.code.as_str() {
                "upstream_authentication_failed" => "provider 拒绝了授权码",
                _ => "换取令牌失败",
            };
            return (StatusCode::BAD_GATEWAY, callback_page(false, code)).into_response();
        }
    };
    match finish_authorization(&state, &pending, response).await {
        Ok(()) => (StatusCode::OK, callback_page(true, "凭据已加密保存")).into_response(),
        Err(error) => {
            let detail = error.body.error.code.clone();
            (StatusCode::BAD_GATEWAY, callback_page(false, &detail)).into_response()
        }
    }
}

/// Persist a freshly obtained token as a subscription account.
async fn finish_authorization(
    state: &GatewayContext,
    pending: &PendingAuthorization,
    response: Value,
) -> Result<(), ApiError> {
    let access_token = response
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty() && token.len() <= 8192)
        .ok_or_else(|| ApiError::new(502, "OAUTH_TOKEN_RESPONSE_INVALID"))?;
    let refresh_token = response
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty() && token.len() <= 8192)
        .map(str::to_owned);
    let expires_at = response
        .get("expires_in")
        .and_then(Value::as_u64)
        .map(|seconds| now_ms().saturating_add(seconds.saturating_mul(1000)));
    let account_id = new_id("sub_");
    let platform = pending
        .platform
        .clone()
        .unwrap_or_else(|| PLATFORM_OAUTH2.to_owned());
    let credential = StoredSubscriptionCredential {
        platform: platform.clone(),
        access_token: access_token.to_owned(),
        refresh_token,
        expires_at,
        token_endpoint: Some(pending.token_endpoint.clone()),
        client_id: Some(pending.client_id.clone()),
        client_secret: pending.client_secret.clone(),
        scope: pending.scope.clone(),
        allow_private: pending.allow_private,
    };
    let serialized = serde_json::to_string(&credential)
        .map_err(|_| ApiError::new(500, "OAUTH_CREDENTIAL_INVALID"))?;
    let encrypted = state
        .vault
        .encrypt(&serialized, &account_id)
        .map_err(ApiError::vault)?;
    let account = gateway_domain::SubscriptionAccount {
        id: account_id,
        platform,
        name: pending.name.clone(),
        status: "active".into(),
        expires_at,
        last_refresh_at: Some(now_ms()),
        last_refresh_error: None,
        linked_sources: 0,
        linked_source_ids: Vec::new(),
        created_at: now_ms(),
        updated_at: now_ms(),
    };
    state
        .store
        .create_subscription(&account, encrypted)
        .map_err(ApiError::storage)?;
    Ok(())
}

// ---------------------------------------------------------------- device code --
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceStartInput {
    pub name: String,
    pub device_authorization_endpoint: String,
    pub token_endpoint: String,
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub allow_private: bool,
}

pub async fn device_start(
    State(state): State<GatewayContext>,
    Json(input): Json<DeviceStartInput>,
) -> Result<Json<Value>, ApiError> {
    let invalid = || ApiError::new(400, "INVALID_OAUTH_REQUEST");
    if input.name.trim().is_empty()
        || input.name.len() > 120
        || input.client_id.trim().is_empty()
        || input.client_id.len() > 256
        || input.client_secret.as_ref().is_some_and(|s| s.len() > 8192)
        || input.scope.as_ref().is_some_and(|s| s.len() > 512)
    {
        return Err(invalid());
    }
    validate_endpoint(&input.device_authorization_endpoint, input.allow_private)?;
    validate_endpoint(&input.token_endpoint, input.allow_private)?;
    let mut form: Vec<(&str, &str)> = vec![("client_id", input.client_id.as_str())];
    if let Some(secret) = input.client_secret.as_deref() {
        form.push(("client_secret", secret));
    }
    if let Some(scope) = input.scope.as_deref().filter(|s| !s.trim().is_empty()) {
        form.push(("scope", scope));
    }
    let response = state
        .relay
        .token_request(
            &input.device_authorization_endpoint,
            input.allow_private,
            &form,
        )
        .await
        .map_err(|_| ApiError::new(502, "OAUTH_DEVICE_ENDPOINT_FAILED"))?;
    let device_code = response
        .get("device_code")
        .and_then(Value::as_str)
        .filter(|code| !code.is_empty() && code.len() <= 8192)
        .ok_or_else(|| ApiError::new(502, "OAUTH_DEVICE_RESPONSE_INVALID"))?
        .to_owned();
    let user_code = response
        .get("user_code")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::new(502, "OAUTH_DEVICE_RESPONSE_INVALID"))?
        .to_owned();
    let verification_uri = response
        .get("verification_uri")
        .or_else(|| response.get("verification_url"))
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::new(502, "OAUTH_DEVICE_RESPONSE_INVALID"))?
        .to_owned();
    let id = state
        .auth_flows
        .insert(PendingAuthorization {
            created: Instant::now(),
            name: input.name.trim().to_owned(),
            allow_private: input.allow_private,
            token_endpoint: input.token_endpoint.clone(),
            client_id: input.client_id.clone(),
            client_secret: input.client_secret.clone(),
            scope: input.scope.clone(),
            redirect_uri: String::new(),
            code_verifier: None,
            device_code: Some(device_code),
            kind: PendingKind::Device,
            manual_code: false,
            platform: None,
        })
        .await?;
    Ok(Json(json!({
        "authorization_id": id,
        "user_code": user_code,
        "verification_uri": verification_uri,
        // Copy the provider's interval when it sends one; stay above zero so a
        // provider cannot make the gateway hammer its endpoint.
        "interval_seconds": response
            .get("interval")
            .and_then(Value::as_u64)
            .map(|seconds| seconds.clamp(1, 60))
            .unwrap_or(DEVICE_POLL_INTERVAL.as_secs()),
        "expires_in": response
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or(DEVICE_MAX_WAIT.as_secs()),
    })))
}

/// Poll the token endpoint once for a device-code attempt.
///
/// Returns `pending` while the provider is still waiting for the user, and
/// `authorized` once the account exists. Polling is deliberately driven by the
/// console (one request per user-visible tick) instead of a background loop:
/// the pending state lives in this process, and a stalled flow must not hold a
/// task forever.
pub async fn device_poll(
    State(state): State<GatewayContext>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Value>, ApiError> {
    // Claim the attempt atomically BEFORE any network call. Two concurrent
    // polls of the same id must not both exchange the device code and create
    // two accounts; the loser sees 410 because the id is already consumed.
    let Some(pending) = state.auth_flows.claim(&id).await else {
        return Err(ApiError::new(410, "OAUTH_AUTHORIZATION_EXPIRED"));
    };
    if pending.kind != PendingKind::Device {
        return Err(ApiError::new(400, "OAUTH_AUTHORIZATION_MISMATCH"));
    }
    let Some(device_code) = pending.device_code.clone() else {
        return Err(ApiError::new(400, "OAUTH_AUTHORIZATION_MISMATCH"));
    };
    let mut form = vec![
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("device_code", device_code.as_str()),
        ("client_id", pending.client_id.as_str()),
    ];
    if let Some(secret) = pending.client_secret.as_deref() {
        form.push(("client_secret", secret));
    }
    // RFC 8628 signals "still waiting" with a 400 body, so the classified
    // variant is required here: treating every 400 as pending would hide a
    // refused or expired grant forever.
    let response = match state
        .relay
        .token_request_classified(&pending.token_endpoint, pending.allow_private, &form)
        .await
    {
        Ok(response) => response,
        Err(failure) => {
            return match failure {
                // Still waiting: put the attempt back so the next tick can
                // continue, preserving its original creation time.
                gateway_relay::OAuthFailure::Pending => {
                    state.auth_flows.restore(id.clone(), pending).await;
                    Ok(Json(json!({"status": "pending"})))
                }
                gateway_relay::OAuthFailure::SlowDown => {
                    let interval = DEVICE_POLL_INTERVAL.as_secs() + 5;
                    state.auth_flows.restore(id.clone(), pending).await;
                    Ok(Json(json!({
                        "status": "pending",
                        "interval_seconds": interval,
                    })))
                }
                // Terminal: the claim already removed it, nothing to restore.
                gateway_relay::OAuthFailure::Expired => {
                    Err(ApiError::new(410, "OAUTH_AUTHORIZATION_EXPIRED"))
                }
                gateway_relay::OAuthFailure::Denied => {
                    Err(ApiError::new(401, "OAUTH_DEVICE_DENIED"))
                }
                // A transport failure is retryable by the console: restore the
                // attempt rather than burning the user's flow.
                gateway_relay::OAuthFailure::Transport => {
                    state.auth_flows.restore(id.clone(), pending).await;
                    Err(ApiError::new(502, "OAUTH_TOKEN_ENDPOINT_FAILED"))
                }
                gateway_relay::OAuthFailure::Other => {
                    state.auth_flows.restore(id.clone(), pending).await;
                    Err(ApiError::new(502, "OAUTH_TOKEN_ENDPOINT_FAILED"))
                }
            };
        }
    };
    finish_authorization(&state, &pending, response).await?;
    Ok(Json(json!({"status": "authorized"})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_matches_rfc7636_example() {
        // RFC 7636 Appendix B: the published verifier/challenge pair.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn random_tokens_are_url_safe_and_unique() {
        let first = random_token(32);
        let second = random_token(32);
        assert_ne!(first, second);
        assert!(first
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert!(first.len() >= 40);
    }

    #[test]
    fn redirect_must_target_the_gateway_callback() {
        let base = PkceStartInput {
            name: "x".into(),
            authorize_endpoint: "https://provider.example/authorize".into(),
            token_endpoint: "https://provider.example/token".into(),
            client_id: "cid".into(),
            client_secret: None,
            scope: None,
            redirect_uri: "https://gateway.example/api/v1/subscriptions/oauth/callback".into(),
            allow_private: false,
        };
        base.validate().unwrap();
        let mut foreign = base.clone();
        foreign.redirect_uri = "https://attacker.example/steal".into();
        assert!(foreign.validate().is_err());
        let mut empty_name = base;
        empty_name.name = "  ".into();
        assert!(empty_name.validate().is_err());
    }
}
