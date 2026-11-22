//! Device authorization for upstreams that only serve their own client.
//!
//! This is the missing half of "client reverse proxy" (see `REQUIREMENTS.md`
//! §1.1). Such an upstream issues a login token only through its **own**
//! device-authorization endpoints, so the gateway has to run that flow itself —
//! there is no API key to paste, and the token expires in weeks.
//!
//! The shape is: the gateway asks the platform for a `state` and an
//! authorization URL, shows the URL to the operator, and polls until the
//! operator finishes logging in in their own browser. Nothing runs on the
//! operator's machine and no local port is involved, which is what makes this
//! deployable on a server.
//!
//! Deliberately server-side only: the polling happens in this process, not in
//! the console. A browser tab is not a reliable place to finish a 27-day
//! credential exchange.

use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use gateway_domain::{new_id, now_ms, WorkBuddyConnector, PLATFORM_CLINE, PLATFORM_WORKBUDDY};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

/// Base URL for the platform's login endpoints.
///
/// The constants above are the real service. The environment override exists
/// only so the integration test can point the *same code path* at a simulated
/// platform; production never sets it, and an unparseable value is ignored
/// rather than used, so a stray variable cannot redirect a real login.
fn platform_base() -> String {
    if let Ok(overridden) = std::env::var("GATEWAY_LOGIN_PLATFORM_BASE") {
        if overridden.starts_with("http://127.0.0.1:")
            || overridden.starts_with("http://localhost:")
        {
            return overridden;
        }
    }
    WorkBuddyConnector::API_BASE.to_owned()
}

/// How long a pending login survives before the operator must restart.
const PENDING_TTL: Duration = Duration::from_secs(600);
/// Poll interval. The platform rate-limits aggressive polling, and the operator
/// needs tens of seconds to log in anyway.
const POLL_INTERVAL: Duration = Duration::from_secs(3);
/// Bound on pending logins, so a stuck flow cannot grow the map without limit.
const MAX_PENDING: usize = 16;

/// One in-flight device authorization.
#[derive(Debug, Clone)]
struct Pending {
    created: Instant,
    platform: String,
    /// Opaque state the platform gave us; also the identifier we track.
    state: String,
    /// URL the operator opens to log in.
    auth_url: String,
    /// Account display name, chosen before the flow starts.
    name: String,
    /// Set once the platform hands back a token.
    outcome: Option<Outcome>,
    /// The catalogue entry this flow belongs to, for platforms driven by a
    /// provider manifest rather than a compiled-in connector. `None` means the
    /// platform has its own path below.
    provider: Option<ProviderFlow>,
}

/// Everything a manifest-driven flow needs after it starts.
///
/// Copied out of the catalogue at start time rather than looked up per poll: a
/// manifest edited mid-login must not change where the poll is sent, or a grant
/// could be exchanged against a different endpoint than the one that issued it.
#[derive(Debug, Clone)]
struct ProviderFlow {
    token_endpoint: String,
    pending: crate::device_flow::Pending,
    poll_headers: Vec<String>,
    /// A QR flow polls the same endpoint but reports its state in the body, so
    /// `pending` alone is not enough to judge the answer.
    qr: bool,
    /// The platform redirects the browser back instead of being polled, and the
    /// callback carries the credential itself rather than a code to exchange.
    /// Trae does this: `?refreshToken=…&userInfo=…&userJwt=…`. The distinction
    /// matters because an exchange against a token endpoint would never complete.
    token_direct: bool,
    /// PKCE verifier for the device/code grant, when the platform requires PKCE.
    /// It never leaves this process: only its SHA-256 challenge was sent.
    code_verifier: Option<String>,
    /// The OAuth client id, repeated on the poll by RFC 8628 platforms.
    client_id: Option<String>,
    /// Encoding the platform expects for the poll body.
    body_encoding: gateway_plugin_registry::providers::LoginBody,
    /// How the token poll is issued (POST body vs GET query).
    poll_method: gateway_plugin_registry::providers::LoginPollMethod,
    /// Key carrying the grant on the poll (`device_code`, or `state` for WorkBuddy).
    poll_field: Option<String>,
    /// A per-attempt nonce the poll must repeat verbatim (Qoder). It is chosen when
    /// the authorize URL is built, so it cannot be regenerated at poll time.
    poll_nonce: Option<String>,
    /// Client pair issued by the registration step, when the platform has none.
    registered_client: Option<(String, Option<String>)>,
    /// The platform signs its login requests.
    signature: Option<gateway_plugin_registry::providers::LoginSignature>,
    /// The credential was issued by the authorization response itself, so the poll
    /// reports it without contacting the platform again.
    preauthorized: Option<Outcome>,
    /// The platform spells its JSON body fields in camelCase (AWS SSO OIDC).
    camel_case_fields: bool,
}

/// Percent-encode one form value.
///
/// Written out rather than pulled from a crate so the encoding is exactly the RFC
/// 3986 unreserved set plus `space -> %20`: a stray `+` or an unescaped `&` in a
/// scope string would split the form body the platform parses.
fn urlencoding(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Compute a platform's login-request signature.
///
/// Only one recipe is implemented, and that is deliberate: a manifest may declare
/// *that* a platform signs its login requests, but the recipe itself is protocol, not
/// configuration. GLM's is `md5("<timestamp>-<nonce>-<secret>")` where the timestamp
/// has its second-to-last digit replaced by a checksum of all its digits — verified
/// against three independent open-source clients, which agree on the constant and the
/// transformation. A guessed signature produces `40001 bad request`, which reads as a
/// rejected login.
fn login_signature(
    template: gateway_plugin_registry::providers::LoginSignatureTemplate,
    secret: &str,
) -> (String, String, String) {
    use gateway_plugin_registry::providers::LoginSignatureTemplate as Template;
    match template {
        Template::Glm => {
            let now = now_ms().to_string();
            let digits: Vec<u32> = now.chars().filter_map(|c| c.to_digit(10)).collect();
            let checksum = if digits.len() >= 2 {
                let sum: u32 = digits.iter().sum();
                (sum - digits[digits.len() - 2]) % 10
            } else {
                0
            };
            let timestamp = if now.len() >= 2 {
                format!(
                    "{}{}{}",
                    &now[..now.len() - 2],
                    checksum,
                    &now[now.len() - 1..]
                )
            } else {
                now.clone()
            };
            let nonce = crate::oauth::random_hex(16);
            let sign = {
                use md5::{Digest, Md5};
                let mut hasher = Md5::new();
                hasher.update(format!("{timestamp}-{nonce}-{secret}").as_bytes());
                hasher
                    .finalize()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            };
            (timestamp, nonce, sign)
        }
    }
}

/// Headers for one iFlytek account-service call.
///
/// The signed string is nine lines, two of which are empty when no `x-*` headers are
/// sent — dropping them silently produces a signature mismatch, which the platform
/// reports only as `Unauthorized`. Ported from the official client via
/// `_refs/Patrick130306-loomy2api/loomy2api/signer.py`.
fn account_signature_headers(
    signature: &gateway_plugin_registry::providers::AccountSignature,
    path: &str,
    body: &str,
) -> Vec<(String, String)> {
    use base64::Engine as _;
    let content_type = "application/json";
    let date = httpdate_now();
    let nonce = uuid_v4();
    let md5 = {
        use md5::{Digest, Md5};
        let mut hasher = Md5::new();
        hasher.update(body.as_bytes());
        base64::engine::general_purpose::STANDARD.encode(hasher.finalize())
    };
    let string_to_sign = [
        "POST".to_owned(),
        path.to_owned(),
        String::new(),
        md5.clone(),
        content_type.to_owned(),
        date.clone(),
        nonce.clone(),
        String::new(),
        String::new(),
    ]
    .join("\n");
    let digest = {
        use hmac::{Hmac, Mac};
        let mut mac = Hmac::<sha1::Sha1>::new_from_slice(signature.key_secret.as_bytes())
            .expect("HMAC accepts any key length");
        mac.update(string_to_sign.as_bytes());
        mac.finalize().into_bytes()
    };
    let sign = base64::engine::general_purpose::STANDARD.encode(digest);
    let mut headers = vec![
        (
            "authorization".to_owned(),
            format!("{} {}:{}", signature.scheme, signature.key_id, sign),
        ),
        ("date".to_owned(), date),
        ("nonce".to_owned(), nonce),
        ("content-type".to_owned(), content_type.to_owned()),
        ("content-md5".to_owned(), md5),
    ];
    if let (Some(name), Some(value)) = (&signature.version_header, &signature.version) {
        headers.push((name.clone(), value.clone()));
    }
    headers
}

/// RFC 1123 date in GMT, the format the account service validates.
fn httpdate_now() -> String {
    // `chrono` is not a dependency; the format is fixed-width and derived from the
    // epoch, so it is built directly.
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let secs = now_ms() / 1000;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // 1970-01-01 was a Thursday.
    let weekday = DAYS[(days % 7) as usize];
    // Civil-from-days: Howard Hinnant's algorithm, valid for the whole epoch range.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!(
        "{weekday}, {day:02} {} {year} {hour:02}:{minute:02}:{second:02} GMT",
        MONTHS[(month - 1) as usize]
    )
}

/// A random UUIDv4 in the canonical dashed form.
fn uuid_v4() -> String {
    let bytes = {
        let mut buffer = [0u8; 16];
        use rand::RngCore;
        rand::rngs::OsRng.fill_bytes(&mut buffer);
        buffer
    };
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], (bytes[6] & 0x0f) | 0x40,
        (bytes[7] & 0x3f) | 0x80, bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13],
        bytes[14], bytes[15]
    )
}

#[derive(Debug, Clone)]
struct Outcome {
    access_token: String,
    /// A renewal token, when the platform issues one. Cline does; the WorkBuddy
    /// lane does not, and requires a fresh login instead.
    refresh_token: Option<String>,
    /// Which domain the account belongs to. WorkBuddy rejects a request whose
    /// `X-Domain` does not match the account, so this travels with the
    /// credential rather than being guessed per request.
    domain: Option<String>,
}

#[derive(Default)]
pub struct LoginFlows {
    pending: Mutex<HashMap<String, Pending>>,
    /// Ids currently being exchanged, one per flow.
    ///
    /// The pending map alone cannot express "someone is already talking to the
    /// platform about this flow". Two concurrent polls both read a pending entry,
    /// both exchange the same one-shot grant, and both then try to create an
    /// account — the consume path only stopped the second *write*, not the second
    /// network exchange. For WorkBuddy and Cline that grant is single-use, so the
    /// duplicate exchange is either wasted or invalidates the first.
    ///
    /// Claiming under its own lock makes "check, then talk to the platform"
    /// exclusive per flow; a caller that cannot claim answers `pending` instead of
    /// calling out. The claim is always released, so a failed exchange can be
    /// retried by a later poll rather than wedging the flow.
    exchanging: Mutex<std::collections::HashSet<String>>,
}

impl LoginFlows {
    async fn insert(&self, entry: Pending) -> Result<String, ApiError> {
        let mut pending = self.pending.lock().await;
        pending.retain(|_, entry| entry.created.elapsed() < PENDING_TTL);
        if pending.len() >= MAX_PENDING {
            return Err(ApiError::new(429, "TOO_MANY_PENDING_LOGINS"));
        }
        let id = new_id("login_");
        pending.insert(id.clone(), entry);
        Ok(id)
    }

    /// Read a flow and claim exclusive right to exchange it with the platform.
    ///
    /// `None` means the flow is gone or expired. `Some(None)` means another poll
    /// already holds the claim: answer `pending` and do not contact the platform.
    async fn claim(&self, id: &str) -> Option<Option<Pending>> {
        let entry = {
            let pending = self.pending.lock().await;
            let entry = pending.get(id)?;
            if entry.created.elapsed() >= PENDING_TTL {
                return None;
            }
            entry.clone()
        };
        let mut exchanging = self.exchanging.lock().await;
        if !exchanging.insert(id.to_owned()) {
            return Some(None);
        }
        Some(Some(entry))
    }

    async fn release(&self, id: &str) {
        let mut exchanging = self.exchanging.lock().await;
        exchanging.remove(id);
    }

    async fn set_outcome(&self, id: &str, outcome: Outcome) {
        let mut pending = self.pending.lock().await;
        if let Some(entry) = pending.get_mut(id) {
            entry.outcome = Some(outcome);
        }
    }

    /// Remove an entry. Used when the operator consumes or abandons it.
    async fn take(&self, id: &str) -> Option<Pending> {
        let mut pending = self.pending.lock().await;
        let entry = pending.remove(id)?;
        (entry.created.elapsed() < PENDING_TTL).then_some(entry)
    }

    /// Drop every finished entry belonging to one platform after it is consumed,
    /// so a completed login cannot be replayed into a second account.
    async fn consume(&self, id: &str) -> Option<Pending> {
        self.take(id).await
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginStartInput {
    /// Connector id. Only platforms this build ships are accepted.
    pub platform: String,
    pub name: String,
    /// Account identifier, for a platform whose flow is a password exchange.
    ///
    /// Used once inside the login request and never stored: what the vault keeps is
    /// the session token the platform issues. A platform that does not need it
    /// ignores it, so one input shape serves every flow.
    #[serde(default)]
    pub login_id: Option<String>,
    /// The account password, for the same flow. Never logged, never persisted.
    #[serde(default)]
    pub password: Option<String>,
}

/// Begin a device authorization against the platform.
pub async fn start(
    State(state): State<GatewayContext>,
    Json(input): Json<LoginStartInput>,
) -> Result<Json<Value>, ApiError> {
    let name = input.name.trim().to_owned();
    if name.is_empty() || name.len() > 120 {
        return Err(ApiError::new(400, "INVALID_LOGIN_REQUEST"));
    }
    // Only platforms whose flow this build actually implements. Naming anything
    // else is a client error, never a silent fallback to another platform's
    // endpoints: the credentials would be handed to the wrong host.
    //
    // Two sources, checked in that order:
    //   1. a catalogue entry with `login = "device"` and parameters — this is the
    //      general path, and any platform added to the catalogue works through it
    //   2. one of the compiled-in connectors, which carry behaviour the general
    //      shape cannot express yet (see `device_flow`'s module note)
    let mut provider_flow: Option<ProviderFlow> = None;
    let (platform, secret_state, auth_url, extra) = match input.platform.as_str() {
        PLATFORM_WORKBUDDY => {
            let (auth_state, auth_url) = begin_workbuddy(&state).await?;
            // The WorkBuddy flow shows a URL and needs nothing else.
            (PLATFORM_WORKBUDDY, auth_state, auth_url, Value::Null)
        }
        PLATFORM_CLINE => {
            let began = begin_cline(&state).await?;
            (
                PLATFORM_CLINE,
                began.device_code,
                began.verification_uri.clone(),
                // A device flow shows a short code for the operator to type.
                json!({
                    "user_code": began.user_code,
                    "verification_uri": began.verification_uri,
                }),
            )
        }
        other => {
            // A password flow completes in one exchange, so it is handled before the
            // pending-flow machinery: there is nothing to poll.
            if let Some(outcome) = begin_with_password(&state, other, &input).await? {
                let created = create_account_at(&state, other, &name, &outcome).await?;
                return Ok(Json(json!({
                    "status": "authorized",
                    "platform": other,
                    "account": created,
                })));
            }
            let begun = begin_from_catalogue(&state, other).await?;
            provider_flow = Some(begun.flow);
            (other, begun.poll_value, begun.authorize_url, begun.detail)
        }
    };
    let id = state
        .login_flows
        .insert(Pending {
            created: Instant::now(),
            platform: platform.to_owned(),
            state: secret_state,
            auth_url: auth_url.clone(),
            name,
            outcome: None,
            provider: provider_flow,
        })
        .await?;
    Ok(Json(json!({
        "login_id": id,
        "platform": platform,
        "authorize_url": auth_url,
        // The operator must open this in their own browser; the gateway never
        // sees their password and never drives a browser.
        "instruction": "Open authorize_url in a browser, finish signing in, then poll this login.",
        "expires_in": PENDING_TTL.as_secs(),
        "detail": extra,
    })))
}

/// Poll one in-flight login. Returns `pending` until the platform issues a token,
/// then creates the account exactly once.
pub async fn poll(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    // Claim the flow before reading it out for an exchange. Two polls arriving
    // together used to both exchange the same one-shot grant; the loser either
    // wasted it or invalidated the winner's token.
    let entry = match state.login_flows.claim(&id).await {
        None => return Err(ApiError::new(410, "LOGIN_EXPIRED")),
        // Someone else is mid-exchange for this flow. Report pending rather than
        // starting a second exchange, and do not touch the grant.
        Some(None) => {
            return Ok(Json(json!({
                "status": "pending",
                "poll_after_ms": POLL_INTERVAL.as_millis() as u64,
            })))
        }
        Some(Some(entry)) => entry,
    };
    // A finished login was already turned into an account by an earlier poll.
    if entry.outcome.is_some() {
        state.login_flows.release(&id).await;
        return Ok(Json(json!({"status": "authorized"})));
    }
    // Each platform answers its own poll; the shape of the exchange differs even
    // though the outer state machine is shared.
    let attempt = match entry.platform.as_str() {
        PLATFORM_WORKBUDDY => fetch_workbuddy_token(&state, &entry.state).await,
        PLATFORM_CLINE => fetch_cline_token(&state, &entry.state).await,
        // A catalogue-driven flow. The provider must still exist: a manifest
        // removed mid-login cannot be polled, and guessing its endpoint would send
        // the grant somewhere the operator never approved.
        _ => match entry.provider.as_ref() {
            Some(flow) => poll_from_catalogue(&state, flow, &entry.state).await,
            None => Err("unsupported platform".to_owned()),
        },
    };
    match attempt {
        Ok(Some(outcome)) => {
            state.login_flows.set_outcome(&id, outcome.clone()).await;
            // Consume on success: one attempt yields one account, and a replayed
            // poll must not mint a second one from the same grant.
            let Some(finished) = state.login_flows.consume(&id).await else {
                state.login_flows.release(&id).await;
                return Err(ApiError::new(410, "LOGIN_EXPIRED"));
            };
            let created = create_account(&state, &finished, &outcome).await;
            // The claim must be dropped whatever the account write did: a failed
            // write should not make the flow un-pollable forever.
            state.login_flows.release(&id).await;
            let created = created?;
            Ok(Json(json!({
                "status": "authorized",
                "account": created,
            })))
        }
        // Still waiting: the platform returns no token until the operator
        // finishes. Not an error, and the claim is released so the next poll can
        // try again.
        // The authorize URL is returned again so a console that lost it (page
        // reload, reopened tab) can show it without restarting the flow and
        // orphaning the operator's in-progress login.
        Ok(None) => {
            state.login_flows.release(&id).await;
            Ok(Json(json!({
                "status": "pending",
                "authorize_url": entry.auth_url,
                "poll_after_ms": POLL_INTERVAL.as_millis() as u64,
            })))
        }
        Err(error) => {
            // A transport failure is reported but the flow stays alive: the
            // operator may still be logging in and a blip should not cancel it.
            state.login_flows.release(&id).await;
            Ok(Json(json!({
                "status": "pending",
                "authorize_url": entry.auth_url,
                "warning": error,
                "poll_after_ms": POLL_INTERVAL.as_millis() as u64,
            })))
        }
    }
}

/// The platform redirected the browser back with the result of a login.
///
/// This is a GET reached by the provider's redirect, not by the console, so it
/// cannot carry the admin header. It is protected the same way the OAuth callback
/// is: by a single-use identifier that only the flow that started it knows.
///
/// Two shapes arrive here, and conflating them is what makes a login hang:
///
///   * `?code=…`  — an authorization code to exchange at the token endpoint
///   * `?refreshToken=…&userInfo=…&userJwt=…` — the credential itself (Trae)
///
/// The provider record decides which, because the flow recorded it at start time.
/// A callback that guesses would either exchange a credential that is not a code,
/// or store a code as if it were one.
pub async fn callback(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Result<Response, ApiError> {
    // Claim before reading the flow out, for the same reason the poll does: a
    // replayed callback would otherwise mint a second account from one grant.
    let entry = match state.login_flows.claim(&id).await {
        None => return Err(ApiError::new(410, "LOGIN_EXPIRED")),
        Some(None) => return Err(ApiError::new(409, "LOGIN_IN_PROGRESS")),
        Some(Some(entry)) => entry,
    };
    // Only a flow whose provider declared a direct callback may finish this way.
    // Checked after claiming so the claim is released on this path too.
    let Some(_flow) = entry.provider.as_ref().filter(|flow| flow.token_direct) else {
        state.login_flows.release(&id).await;
        return Err(ApiError::new(400, "LOGIN_FLOW_UNSUPPORTED"));
    };
    let result = (|| -> Result<Outcome, ApiError> {
        // The credential is whatever the platform sent. Every field is treated as
        // opaque: none of them is parsed for meaning here.
        let token = ["refreshToken", "accessToken", "userJwt", "token", "code"]
            .iter()
            .find_map(|key| query.get(*key).filter(|value| !value.is_empty()))
            .cloned()
            .ok_or_else(|| ApiError::new(400, "LOGIN_CALLBACK_INCOMPLETE"))?;
        if token.len() > 8192 {
            return Err(ApiError::new(400, "LOGIN_CALLBACK_INCOMPLETE"));
        }
        Ok(Outcome {
            access_token: token.clone(),
            // A `refreshToken` is also the renewal credential on this lane, so it
            // is stored as both; a bare access token is not renewable.
            refresh_token: query
                .get("refreshToken")
                .filter(|value| !value.is_empty())
                .cloned(),
            domain: query
                .get("domain")
                .filter(|value| !value.is_empty())
                .cloned(),
        })
    })();
    let outcome = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            // Release so the operator can finish the login again rather than
            // wedging a flow that failed on a malformed callback.
            state.login_flows.release(&id).await;
            return Err(error);
        }
    };
    let Some(finished) = state.login_flows.consume(&id).await else {
        state.login_flows.release(&id).await;
        return Err(ApiError::new(410, "LOGIN_EXPIRED"));
    };
    let created = create_account(&state, &finished, &outcome).await;
    state.login_flows.release(&id).await;
    let account = created?;
    // The browser is the caller here, so the answer is a page rather than JSON:
    // a raw JSON body in a browser tab looks like a failed login to the operator.
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Authorized</title>         <p>Authorization complete. You can close this tab and return to the console.</p>         <p>Account: {}</p>",
        account
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("created")
    );
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response())
}

/// Abandon a login without consuming it.
pub async fn cancel(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    state.login_flows.take(&id).await;
    Ok(Json(json!({"cancelled": true})))
}

/// What a started device flow hands back.
struct ClineStart {
    device_code: String,
    user_code: String,
    verification_uri: String,
}

/// Base URL for Cline's login endpoints, with the same test-only override as
/// the WorkBuddy connector.
fn cline_base() -> String {
    if let Ok(overridden) = std::env::var("GATEWAY_LOGIN_PLATFORM_BASE") {
        if overridden.starts_with("http://127.0.0.1:")
            || overridden.starts_with("http://localhost:")
        {
            return overridden;
        }
    }
    gateway_domain::ClineConnector::API_BASE.to_owned()
}

/// Ask WorkOS for a device code (RFC 8628).
async fn begin_cline(state: &GatewayContext) -> Result<ClineStart, ApiError> {
    use gateway_domain::ClineConnector;
    // The device endpoint is on WorkOS, the exchange is on Cline: two different
    // hosts, and the test override points both at the simulated platform.
    let device_url = if cline_base().contains("127.0.0.1") || cline_base().contains("localhost") {
        format!("{}/authorize/device", cline_base())
    } else {
        ClineConnector::DEVICE_URL.to_owned()
    };
    let body = state
        .relay
        .device_login_request(
            &device_url,
            reqwest::Method::POST,
            &[
                ("Accept", "application/json"),
                ("Content-Type", "application/x-www-form-urlencoded"),
            ],
            Some(&format!("client_id={}", ClineConnector::WORKOS_CLIENT_ID)),
        )
        .await
        .map_err(|error| login_start_error(&error))?;
    let device_code = body
        .get("device_code")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::new(502, "LOGIN_START_FAILED"))?
        .to_owned();
    let user_code = body
        .get("user_code")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::new(502, "LOGIN_START_FAILED"))?
        .to_owned();
    // Prefer the URI that already carries the code, so the operator does not have
    // to type it; the plain verification URI is the fallback.
    let verification_uri = body
        .get("verification_uri_complete")
        .or_else(|| body.get("verification_uri"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::new(502, "LOGIN_START_FAILED"))?
        .to_owned();
    Ok(ClineStart {
        device_code,
        user_code,
        verification_uri,
    })
}

/// Poll WorkOS for a token, then exchange it at Cline.
///
/// Cline's API does not accept a WorkOS token directly: the pair must be
/// registered at Cline's own endpoint first. Skipping that step yields a
/// credential that looks valid and fails every call, so the exchange is part of
/// the login rather than a later fix-up.
async fn fetch_cline_token(
    state: &GatewayContext,
    device_code: &str,
) -> Result<Option<Outcome>, String> {
    use gateway_domain::ClineConnector;
    let loopback = cline_base().contains("127.0.0.1") || cline_base().contains("localhost");
    let authenticate_url = if loopback {
        format!("{}/authenticate", cline_base())
    } else {
        ClineConnector::AUTHENTICATE_URL.to_owned()
    };
    let form = format!(
        "grant_type={}&device_code={}&client_id={}",
        urlencode(ClineConnector::DEVICE_GRANT),
        urlencode(device_code),
        // The poll must present the same client the authorization was started
        // for, or WorkOS treats it as a different application.
        urlencode(ClineConnector::WORKOS_CLIENT_ID)
    );
    // Use the tolerant request: RFC 8628 says "not yet" is **HTTP 400 with
    // `error: authorization_pending`**, which `device_login_request` turns into an
    // Err before the body can be read. That made every poll of a login the operator
    // had not finished yet report `warning: login request failed`, which reads as a
    // broken flow while it is simply waiting.
    let (status, text) = state
        .relay
        .device_login_poll(
            &authenticate_url,
            reqwest::Method::POST,
            &[
                ("Accept", "application/json"),
                ("Content-Type", "application/x-www-form-urlencoded"),
            ],
            Some(&form),
        )
        .await
        .map_err(|_| "login request failed".to_owned())?;
    let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    // RFC 8628: `authorization_pending` means "keep polling", and it is a normal
    // state, not a failure. WorkOS uses 400 for it, so the status is not the test.
    if body.get("error").and_then(Value::as_str) == Some("authorization_pending")
        || body.get("error").and_then(Value::as_str) == Some("slow_down")
    {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(format!("cline poll rejected with {status}"));
    }
    let workos_access = body
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    let Some(workos_access) = workos_access else {
        return Ok(None);
    };
    let workos_refresh = body
        .get("refresh_token")
        .and_then(Value::as_str)
        .unwrap_or("");
    // Exchange for Cline's own pair.
    let register_url = format!("{}{}", cline_base(), ClineConnector::REGISTER_PATH);
    let payload = json!({
        "accessToken": workos_access,
        "refreshToken": workos_refresh,
    })
    .to_string();
    let registered = state
        .relay
        .device_login_request(
            &register_url,
            reqwest::Method::POST,
            &[
                ("Accept", "application/json"),
                ("Content-Type", "application/json"),
            ],
            Some(&payload),
        )
        .await
        .map_err(|_| "cline register failed".to_owned())?;
    let access = registered
        .get("accessToken")
        .or_else(|| registered.get("access_token"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 8192)
        .ok_or_else(|| "cline register returned no token".to_owned())?;
    let refresh = registered
        .get("refreshToken")
        .or_else(|| registered.get("refresh_token"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 8192)
        .map(str::to_owned)
        .or_else(|| (!workos_refresh.is_empty()).then(|| workos_refresh.to_owned()));
    Ok(Some(Outcome {
        access_token: access.to_owned(),
        refresh_token: refresh,
        // Cline has no per-account domain to carry.
        domain: None,
    }))
}

/// Percent-encode a form value.
fn urlencode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Ask the platform for a device-authorization state.
///
/// The three headers are required by the platform's own gateway: without a
/// plausible CLI user agent and a same-origin `Origin`/`Referer`, the request is
/// rejected at the edge before it reaches the auth service.
/// Begin a device flow for a platform that a catalogue entry describes.
///
/// The endpoint, the pending semantics and the poll headers all come from the
/// provider manifest. Nothing here is specific to a platform, which is the point:
/// adding a device platform should be a manifest, not a code change.
/// What a catalogue-driven flow produced, in the shape `start` needs.
struct Begun {
    poll_value: String,
    authorize_url: String,
    detail: Value,
    flow: ProviderFlow,
}

/// Turn a failed authorization request into the error the operator can act on.
///
/// The distinction matters more than the exact code: a 401/403/404 means the
/// platform no longer accepts this login from anyone but its own client, so
/// retrying is pointless and the operator has to paste a credential instead. A 5xx
/// or a transport failure is worth another attempt. Both used to collapse into
/// `LOGIN_START_FAILED`, which reads as "the gateway is broken" and sends the
/// operator to retry a request that will never succeed.
fn login_start_error(error: &gateway_relay::RelayError) -> ApiError {
    // 4xx from the platform's own authorization endpoint: it answered, and the
    // answer was no. Reported as 400 so the response is not marked retryable —
    // repeating the request cannot change the outcome, and the console would
    // otherwise offer a retry button that always fails.
    //
    // Everything else (5xx, or the 502 that `from_transport` produces when no
    // answer arrived) stays a 502: the request may work later.
    // A gateway-side rejection is not the platform's verdict. `invalid_source_url`
    // and `source_address_blocked` carry status 400 and used to be reported as
    // "the platform refused the login" — which is how a URL-validation bug became a
    // statement about four platforms' behaviour.
    if error.code.starts_with("invalid_source_url")
        || error.code.starts_with("source_address_blocked")
        || error.code.starts_with("invalid_plugin_profile")
    {
        return ApiError::new(500, "LOGIN_REQUEST_MALFORMED");
    }
    match error.status {
        401 | 403 | 404 | 400 | 422 => ApiError::new(400, "LOGIN_REFUSED_BY_PLATFORM"),
        _ => ApiError::new(502, "LOGIN_START_FAILED"),
    }
}

/// Exchange an account password for a session, when the platform publishes a key.
///
/// Returns `Ok(None)` when the platform is not a password flow, so the caller falls
/// through to the device/QR path. Returns `Ok(Some(outcome))` when the exchange
/// succeeded — the account is created by the caller, because the shape of the record
/// must match what a polled flow produces.
///
/// The password is used inside this function and dropped. It is never logged, never
/// written to the vault, and never carried on the pending-flow table: what the vault
/// keeps is the session token the platform issued in exchange.
async fn begin_with_password(
    state: &GatewayContext,
    provider_id: &str,
    input: &LoginStartInput,
) -> Result<Option<Outcome>, ApiError> {
    let provider = state
        .providers
        .get(provider_id)
        .ok_or_else(|| ApiError::new(400, "PLATFORM_UNSUPPORTED"))?;
    let Some(params) = provider.login_params.as_ref() else {
        return Ok(None);
    };
    let Some(password) = params.password.as_ref() else {
        return Ok(None);
    };
    // Both values are required; saying which one is missing is more useful than a
    // generic "invalid request".
    let login_id = input
        .login_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 256)
        .ok_or_else(|| ApiError::new(400, "LOGIN_ACCOUNT_REQUIRED"))?;
    let secret = input
        .password
        .as_deref()
        .filter(|value| !value.is_empty() && value.len() <= 256)
        .ok_or_else(|| ApiError::new(400, "LOGIN_PASSWORD_REQUIRED"))?;

    // The envelope both requests carry: client identifiers the platform uses to tell
    // one client build from another. Not secrets — they are baked into the official
    // client.
    //
    // Fresh random values the envelope requires per call (iFlytek's `traceid`). A
    // missing or repeated one is answered with `010003 请求参数错误`, which names
    // neither the field nor the reason.
    let mut base_map: serde_json::Map<String, Value> = params
        .account_signature
        .as_ref()
        .map(|signature| {
            signature
                .base
                .iter()
                .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                .collect()
        })
        .unwrap_or_default();
    if let Some(signature) = &params.account_signature {
        for name in &signature.base_random_hex {
            base_map.insert(name.clone(), Value::String(crate::oauth::random_hex(16)));
        }
    }
    let base = Value::Object(base_map);

    // Step one: the published key and the server nonce. Only the `base` envelope is
    // sent — the key endpoint takes no account data, which is why it is a safe first
    // probe.
    let key_body = json!({ "base": base }).to_string();
    let key_path = url_path(&password.key_endpoint);
    let key_headers = match &params.account_signature {
        Some(signature) => account_signature_headers(signature, &key_path, &key_body),
        None => Vec::new(),
    };
    let key_header_refs: Vec<(&str, &str)> = key_headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let key_reply = state
        .relay
        .device_login_request(
            &password.key_endpoint,
            reqwest::Method::POST,
            &key_header_refs,
            Some(&key_body),
        )
        .await
        .map_err(|error| login_start_error(&error))?;
    let pick = |path: &str| -> Option<String> {
        key_reply
            .pointer(&format!("/{}", path.replace('.', "/")))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    // Distinguish the two hops in the error code: "the key endpoint did not answer"
    // and "the login endpoint refused" are different problems, and collapsing them
    // into one code made the first look like a gateway bug.
    let public_key =
        pick(&password.key_path).ok_or_else(|| ApiError::new(502, "LOGIN_KEY_UNAVAILABLE"))?;
    let rcode =
        pick(&password.nonce_path).ok_or_else(|| ApiError::new(502, "LOGIN_KEY_UNAVAILABLE"))?;

    // Step two: the encrypted password. The platform's key is DER, base64-wrapped.
    let encrypted = rsa_encrypt(&public_key, secret)?;
    let mut param = serde_json::Map::new();
    // Values that parse as JSON go out as that JSON: `type: 1` is the number 1, and
    // `expire: 1209600` is a number too — quoting them changes the request.
    let typed = |value: &str| -> Value {
        serde_json::from_str::<Value>(value).unwrap_or_else(|_| Value::String(value.to_owned()))
    };
    // The fixed `param` fields are protocol literals.
    for (key, value) in &password.param {
        param.insert(key.clone(), typed(value));
    }
    param.insert(
        password.loginid_field.clone(),
        Value::String(login_id.to_owned()),
    );
    param.insert(password.password_field.clone(), Value::String(encrypted));
    param.insert("rcode".to_owned(), Value::String(rcode));
    let login_body = json!({ "base": base, "param": param }).to_string();
    let login_path = url_path(&password.login_endpoint);
    let login_headers = match &params.account_signature {
        Some(signature) => account_signature_headers(signature, &login_path, &login_body),
        None => Vec::new(),
    };
    let login_header_refs: Vec<(&str, &str)> = login_headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let reply = state
        .relay
        .device_login_request(
            &password.login_endpoint,
            reqwest::Method::POST,
            &login_header_refs,
            Some(&login_body),
        )
        .await
        .map_err(|error| login_start_error(&error))?;
    // The account service answers **HTTP 200 with a business code** for a wrong
    // password (`{"code":"220202","desc":"解密密码失败"}`), so a missing token is not
    // by itself a gateway failure — it is the platform saying no. Reporting
    // `LOGIN_START_FAILED` here hid the real reason behind "start failed", which
    // reads as a bug on our side.
    let refusal = reply
        .get("desc")
        .or_else(|| reply.get("message"))
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned);
    let success = reply
        .get("code")
        .and_then(Value::as_str)
        .map(|code| code == "000000")
        .unwrap_or(true);
    let access = crate::device_flow::read_token(&reply)
        .or_else(|| {
            reply
                .pointer("/data/session")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .ok_or_else(|| {
            if !success && refusal.is_some() {
                ApiError::new(400, "LOGIN_CREDENTIAL_REFUSED")
            } else {
                ApiError::new(502, "LOGIN_START_FAILED")
            }
        })?;
    Ok(Some(Outcome {
        access_token: access,
        refresh_token: None,
        domain: None,
    }))
}

/// Path component of a URL, for the signature's second line.
fn url_path(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .map(|parsed| parsed.path().to_owned())
        .unwrap_or_else(|| url.to_owned())
}

/// Encrypt a password with the platform's published RSA key.
///
/// PKCS#1 v1.5 against a base64 DER SubjectPublicKeyInfo, which is what the iFlytek
/// account service hands out. The result is base64 — the platform base64-decodes it
/// before decrypting.
fn rsa_encrypt(public_key_b64: &str, plaintext: &str) -> Result<String, ApiError> {
    use base64::Engine as _;
    // The platform publishes a base64 DER SubjectPublicKeyInfo. This build's `rsa`
    // feature set exposes `from_public_key_pem`, not the DER entry point, so the DER
    // body is wrapped in PEM framing — the same bytes, no extra feature flag.
    let body: String = public_key_b64
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let pem = format!(
        "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
        body.as_bytes()
            .chunks(64)
            .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
            .collect::<Vec<_>>()
            .join("\n")
    );
    let key = {
        // `from_public_key_pem` / `from_public_key_der` live on the pkcs8 trait, not
        // on the key type; without the import the call reads as "no such function".
        use rsa::pkcs8::DecodePublicKey as _;
        rsa::RsaPublicKey::from_public_key_pem(&pem)
    }
    .map_err(|_| ApiError::new(502, "LOGIN_START_FAILED"))?;
    let mut rng = rand::thread_rng();
    let encrypted = key
        .encrypt(&mut rng, rsa::Pkcs1v15Encrypt, plaintext.as_bytes())
        .map_err(|_| ApiError::new(500, "LOGIN_PASSWORD_ENCRYPT_FAILED"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(encrypted))
}

/// Begin a login for a platform that a catalogue entry describes.
///
/// Both device and QR flows start on the platform's own endpoint; they differ in
/// what the operator does with the answer (open a URL vs scan an image), and in
/// how a poll reports "not yet". Those differences are declared per provider, so
/// this function has no platform name in it.
async fn begin_from_catalogue(
    state: &GatewayContext,
    provider_id: &str,
) -> Result<Begun, ApiError> {
    use gateway_plugin_registry::providers::LoginKind;
    let provider = state
        .providers
        .get(provider_id)
        .ok_or_else(|| ApiError::new(400, "PLATFORM_UNSUPPORTED"))?;
    if !matches!(provider.login, LoginKind::Device | LoginKind::Qr) {
        // The catalogue said this platform is not a flow this endpoint can start.
        // Starting one anyway would send the operator to a page they cannot finish.
        return Err(ApiError::new(400, "LOGIN_FLOW_UNSUPPORTED"));
    }
    let params = provider
        .login_params
        .as_ref()
        .ok_or_else(|| ApiError::new(500, "LOGIN_FLOW_UNSUPPORTED"))?;
    let token_endpoint = params
        .token_endpoint
        .as_deref()
        .ok_or_else(|| ApiError::new(500, "LOGIN_FLOW_UNSUPPORTED"))?;
    let pending = crate::device_flow::Pending::from_pending(params.pending);

    // Some platforms have no "create the device code" call at all: the operator's
    // browser is sent to the platform's own authorization page with a locally
    // generated PKCE challenge, and only the *poll* is an HTTP call to the gateway.
    //
    // Qoder works this way — `qoder2api-hub-main/qoder_accounts.py:3229` builds the
    // URL client-side and there is no `deviceToken/create` endpoint anywhere in the
    // reference implementations. Requiring `device_authorization_endpoint` made this
    // whole class of flow unreachable.
    let Some(device_endpoint) = params.device_authorization_endpoint.as_deref() else {
        let Some(authorize) = params.authorize_endpoint.as_deref() else {
            return Err(ApiError::new(500, "LOGIN_FLOW_UNSUPPORTED"));
        };
        let verifier = crate::oauth::random_token(48);
        let challenge = crate::oauth::pkce_challenge(&verifier);
        // The nonce is part of this attempt's identity: it goes into the authorize
        // URL and must be presented unchanged on every poll. Regenerating it per poll
        // answers `DeviceTokenNonceRequired` even though a nonce *was* sent — the
        // platform is matching it against the URL the operator opened, not merely
        // checking for the parameter's presence.
        let nonce = crate::oauth::random_token(16);
        let mut url =
            url::Url::parse(authorize).map_err(|_| ApiError::new(500, "LOGIN_FLOW_UNSUPPORTED"))?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("challenge", &challenge);
            query.append_pair("challenge_method", "S256");
            query.append_pair("nonce", &nonce);
            if let Some(client_id) = &params.client_id {
                query.append_pair("client_id", client_id);
            }
            // A machine id the platform uses to tell sessions apart. Random per
            // attempt: it is a correlation value, not a credential.
            query.append_pair("machine_id", &crate::oauth::random_token(32));
        }
        let flow = ProviderFlow {
            token_endpoint: token_endpoint.to_owned(),
            pending,
            poll_headers: params.poll_headers.clone(),
            qr: false,
            token_direct: params.token_direct_callback,
            code_verifier: Some(verifier.clone()),
            client_id: params.client_id.clone(),
            body_encoding: params.body_encoding,
            poll_method: params.poll_method,
            poll_field: params.poll_field.clone(),
            // Presented verbatim on every poll, alongside the verifier.
            poll_nonce: Some(nonce),
            // Heuristic: a flow that builds its own authorize URL never registers a
            // client and never signs, so both stay empty here.
            registered_client: None,
            signature: None,
            preauthorized: None,
            camel_case_fields: false,
        };
        return Ok(Begun {
            // The poll presents the verifier itself; the platform matches it against
            // the challenge it saw.
            poll_value: verifier,
            authorize_url: url.to_string(),
            detail: json!({ "verification_uri": authorize }),
            flow,
        });
    };

    // The authorization request is built from the manifest, not from one hard-coded
    // shape. Each of these knobs exists because omitting it produced a 4xx that
    // looked like the platform refusing the login:
    //
    //   * WorkBuddy answers `10001: platform is empty` unless `platform` travels in
    //     the **query** and the four `X-No-*` headers are present.
    //   * Cline's grant is a **form** post to WorkOS; sending JSON to api.cline.bot
    //     answers 401 "use the latest version of Cline".
    //   * MiniMax and Qwen require PKCE; without a `code_challenge` they reject the
    //     request outright.

    // PKCE: the verifier stays in this process, only the challenge goes out.
    let verifier = params.pkce.then(|| crate::oauth::random_token(48));
    let challenge = verifier.as_deref().map(crate::oauth::pkce_challenge);

    // A public client registered on the fly, when the platform has no fixed one.
    // AWS SSO OIDC works this way: register, then present the issued pair on the
    // device grant and on every poll. The pair lives only in this flow.
    let mut registered_id: Option<String> = None;
    let mut registered_secret: Option<String> = None;
    if let Some(register) = &params.register {
        let body = Value::Object(
            register
                .body
                .iter()
                // A value that parses as JSON (an array of scopes, for instance) is
                // sent as that JSON, not as its string spelling.
                .map(|(key, value)| {
                    (
                        key.clone(),
                        serde_json::from_str::<Value>(value)
                            .unwrap_or_else(|_| Value::String(value.clone())),
                    )
                })
                .collect(),
        )
        .to_string();
        let response = state
            .relay
            .device_login_request(
                &register.endpoint,
                reqwest::Method::POST,
                &[("content-type", "application/json")],
                Some(&body),
            )
            .await
            .map_err(|error| login_start_error(&error))?;
        // Dotted path -> JSON pointer. Written as a plain function so both lookups
        // share one implementation without a closure called exactly once.
        fn pick_path(response: &Value, path: &str) -> Option<String> {
            response
                .pointer(&format!("/{}", path.replace('.', "/")))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        }
        registered_id = pick_path(&response, &register.client_id_path);
        registered_secret = register
            .client_secret_path
            .as_deref()
            .and_then(|path| pick_path(&response, path));
        if registered_id.is_none() {
            return Err(ApiError::new(502, "LOGIN_START_FAILED"));
        }
    }

    let mut query: Vec<(String, String)> = params
        .auth_query
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    if let Some(challenge) = &challenge {
        query.push(("code_challenge".into(), challenge.clone()));
        query.push(("code_challenge_method".into(), "S256".into()));
    }
    let endpoint = match url::Url::parse(device_endpoint) {
        Ok(mut url) => {
            if !query.is_empty() {
                url.query_pairs_mut().extend_pairs(&query);
            }
            url.to_string()
        }
        Err(_) => return Err(ApiError::new(500, "LOGIN_FLOW_UNSUPPORTED")),
    };

    let mut fields: Vec<(&str, String)> = Vec::new();
    // A registered client supersedes the manifest's fixed id: the platform issued it
    // for this attempt and will not accept any other.
    match (&registered_id, &params.client_id) {
        (Some(id), _) => fields.push(("client_id", id.clone())),
        (None, Some(client_id)) => fields.push(("client_id", client_id.clone())),
        (None, None) => {}
    }
    if let Some(secret) = &registered_secret {
        fields.push(("client_secret", secret.clone()));
    }
    if let Some(scope) = &params.scopes {
        fields.push(("scope", scope.clone()));
    }
    if let Some(audience) = &params.audience {
        fields.push(("audience", audience.clone()));
    }
    if let Some(challenge) = &challenge {
        fields.push(("code_challenge", challenge.clone()));
        fields.push(("code_challenge_method", "S256".into()));
    }
    // Protocol literals the platform reads from the body (AWS's `startUrl`).
    for (key, value) in &params.auth_body {
        fields.push((key.as_str(), value.clone()));
    }
    use gateway_plugin_registry::providers::LoginBody;
    // AWS spells the same OAuth fields in camelCase; the RFC 8628 form platforms use
    // snake_case. Translating here keeps one field list for every flow.
    let camel = |key: &str| -> String {
        if !params.camel_case_fields {
            return key.to_owned();
        }
        let mut out = String::with_capacity(key.len());
        let mut upper = false;
        for ch in key.chars() {
            if ch == '_' {
                upper = true;
            } else if upper {
                out.extend(ch.to_uppercase());
                upper = false;
            } else {
                out.push(ch);
            }
        }
        out
    };
    let (body, content_type) = match params.body_encoding {
        // Every parameter already went into the query string; the platform wants an
        // empty object rather than no request at all.
        LoginBody::Query => (Some("{}".to_owned()), None),
        LoginBody::Json => (
            Some(
                Value::Object(
                    fields
                        .iter()
                        .map(|(key, value)| (camel(key), Value::String(value.clone())))
                        .collect(),
                )
                .to_string(),
            ),
            Some("application/json"),
        ),
        LoginBody::Form => (
            Some(
                fields
                    .iter()
                    .map(|(key, value)| format!("{key}={}", urlencoding(value)))
                    .collect::<Vec<_>>()
                    .join("&"),
            ),
            Some("application/x-www-form-urlencoded"),
        ),
    };

    let mut headers: Vec<(&str, String)> = params
        .auth_headers
        .iter()
        .map(|(key, value)| (key.as_str(), value.clone()))
        .collect();
    if let Some(content_type) = content_type {
        headers.push(("content-type", content_type.to_owned()));
    }
    // A signature the platform computes over the request. Declared per provider, with
    // the recipe fixed in code: GLM answers `40001 bad request` to anything else, and
    // that error reads as a rejected login rather than a wrong signature.
    if let Some(signature) = &params.signature {
        let (timestamp, nonce, sign) = login_signature(
            signature.template,
            signature.secret.as_deref().unwrap_or(""),
        );
        headers.push((signature.header.as_str(), sign));
        headers.push((signature.timestamp_header.as_str(), timestamp));
        headers.push((signature.nonce_header.as_str(), nonce));
        // Fresh identifiers the platform wants alongside the signature. Random per
        // request: they correlate one exchange, they are not credentials. Hex, not
        // base64url — GLM rejects a value containing `-` or `_` with a generic
        // `bad request`.
        for name in &signature.random_hex_headers {
            headers.push((name.as_str(), crate::oauth::random_hex(16)));
        }
    }
    let header_refs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();

    let body = state
        .relay
        .device_login_request(
            &endpoint,
            reqwest::Method::POST,
            &header_refs,
            body.as_deref(),
        )
        .await
        .map_err(|error| login_start_error(&error))?;

    let flow = ProviderFlow {
        token_endpoint: token_endpoint.to_owned(),
        pending,
        poll_headers: params.poll_headers.clone(),
        qr: provider.login == LoginKind::Qr,
        token_direct: params.token_direct_callback,
        // The verifier never leaves this process; the poll presents it so the
        // platform can bind the token to the challenge it saw.
        code_verifier: verifier,
        // A registered client supersedes the manifest's fixed id on the poll too:
        // AWS SSO ties the grant to the pair it issued for this attempt.
        client_id: registered_id.clone().or_else(|| params.client_id.clone()),
        body_encoding: params.body_encoding,
        poll_method: params.poll_method,
        poll_field: params.poll_field.clone(),
        poll_nonce: None,
        registered_client: registered_id
            .clone()
            .map(|id| (id, registered_secret.clone())),
        signature: params.signature.clone(),
        preauthorized: None,
        camel_case_fields: params.camel_case_fields,
    };

    // A platform whose authorization answer already carries the credential has
    // nothing to poll: the flow is complete as soon as the request returns. GLM's
    // guest lane is this shape.
    if params.token_from_start {
        let access = crate::device_flow::read_token(&body)
            .ok_or_else(|| ApiError::new(502, "LOGIN_START_FAILED"))?;
        let refresh = crate::device_flow::read_refresh(&body);
        let outcome = Outcome {
            access_token: access,
            refresh_token: refresh,
            // No domain claim to read: GLM does not bind the credential to one.
            domain: None,
        };
        return Ok(Begun {
            poll_value: String::new(),
            authorize_url: provider.login_url.clone().unwrap_or_default(),
            detail: Value::Null,
            // Recording the outcome here means the first poll reports it finished
            // instead of contacting a token endpoint that has nothing to add.
            flow: ProviderFlow {
                preauthorized: Some(outcome),
                ..flow
            },
        });
    }

    if provider.login == LoginKind::Qr {
        let qr = crate::device_flow::read_qr_start(&body)
            .ok_or_else(|| ApiError::new(502, "LOGIN_START_FAILED"))?;
        return Ok(Begun {
            poll_value: qr.poll_value,
            // Shown to the operator, so it must be the platform's own host. The
            // manifest's login_url is the trusted anchor.
            authorize_url: qr.authorize_url.unwrap_or_default(),
            detail: json!({ "qr_png": qr.image_base64 }),
            flow,
        });
    }

    let started = crate::device_flow::read_start(&body, params)
        .ok_or_else(|| ApiError::new(502, "LOGIN_START_FAILED"))?;
    // The authorize URL is opened in the operator's browser, so it must belong to
    // the platform: the manifest's own login_url is the anchor, and a response URL
    // The URL the operator will open. A response URL is preferred — it is the one that
    // carries the code — but it must be https and must belong to the platform.
    //
    // `login_url` is the anchor; `authorize_hosts` names any additional host the
    // platform legitimately answers from. AWS is why this exists: its device flow
    // lives on `view.awsapps.com` while the platform's own site is `kiro.dev`, and
    // requiring the two to match sent the operator to a marketing page with no code
    // in it.
    let authorize_url = {
        let candidate = started.authorize_url.trim().to_owned();
        let response_host = host_of(&candidate);
        let anchor_host = provider.login_url.as_deref().and_then(host_of);
        let declared = params
            .authorize_hosts
            .iter()
            .any(|host| response_host.as_deref() == Some(host.as_str()));
        let accepted = candidate.starts_with("https://")
            && (anchor_host.is_none() || response_host == anchor_host || declared);
        if accepted {
            candidate
        } else {
            provider
                .login_url
                .clone()
                .unwrap_or_else(|| candidate.clone())
        }
    };
    Ok(Begun {
        poll_value: started.poll_value,
        authorize_url,
        detail: json!({ "user_code": started.user_code }),
        flow,
    })
}

/// Host part of a URL, for comparing where a response points.
fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_owned))
}

/// Poll a catalogue-driven flow.
async fn poll_from_catalogue(
    state: &GatewayContext,
    flow: &ProviderFlow,
    poll_value: &str,
) -> Result<Option<Outcome>, String> {
    // The authorization response already carried the credential (GLM's guest lane).
    // Reporting it here rather than at start keeps the console's state machine
    // unchanged: it still starts a flow and then polls for the result.
    if let Some(outcome) = &flow.preauthorized {
        return Ok(Some(outcome.clone()));
    }
    // Owned values: a signature is computed per poll, so borrowing from `flow` would
    // need leaks. The header list is small and short-lived.
    let mut owned_headers: Vec<(String, String)> = flow
        .poll_headers
        .iter()
        // The value is part of the platform's protocol, not a secret: these say
        // "this client is not authenticated", which is what makes the poll work.
        .map(|name| (name.clone(), "true".to_owned()))
        .collect();
    // The poll body follows the same encoding the authorization request used, and
    // carries the PKCE verifier when the platform asked for PKCE. Sending JSON to a
    // form-only token endpoint is what makes a correctly-authorized login look like
    // a rejected one.
    //
    // The grant's key is declared (`poll_field`): RFC 8628 calls it `device_code`,
    // WorkBuddy calls it `state` and rejects a body that also carries `grant_type`.
    let grant_field = flow.poll_field.as_deref().unwrap_or("device_code");
    // An empty `poll_field` means the platform has no separate grant value: the
    // verifier and nonce collected below *are* the whole credential of the poll
    // (Qoder). Emitting `device_code=` there would be a parameter the platform does
    // not read, and a non-empty one that looks like a malformed grant.
    let mut fields: Vec<(&str, String)> = if grant_field.is_empty() {
        Vec::new()
    } else {
        vec![(grant_field, poll_value.to_owned())]
    };
    // `grant_type` belongs to the RFC 8628 shape only; a platform that names its own
    // grant field does not want it.
    if flow.poll_field.is_none() {
        fields.push((
            "grant_type",
            "urn:ietf:params:oauth:grant-type:device_code".to_owned(),
        ));
    }
    // A registered client is presented on the poll as well: AWS SSO binds the grant
    // to the pair it issued, and a poll with a different client id is a different
    // application as far as it is concerned.
    if let Some((_, Some(secret))) = &flow.registered_client {
        if let Some((id, _)) = &flow.registered_client {
            fields.push(("client_id", id.clone()));
        }
        fields.push(("client_secret", secret.clone()));
    }
    // The same signature header group the start request carried.
    if let Some(signature) = &flow.signature {
        let (timestamp, nonce, sign) = login_signature(
            signature.template,
            signature.secret.as_deref().unwrap_or(""),
        );
        owned_headers.push((signature.header.clone(), sign));
        owned_headers.push((signature.timestamp_header.clone(), timestamp));
        owned_headers.push((signature.nonce_header.clone(), nonce));
    }
    if let Some(client_id) = &flow.client_id {
        fields.push(("client_id", client_id.clone()));
    }
    if let Some(verifier) = &flow.code_verifier {
        fields.push(("code_verifier", verifier.clone()));
    }
    // Qoder matches the poll against the nonce it embedded in the authorize URL, so
    // the same value has to travel here — under its own name, `nonce`.
    if let Some(nonce) = &flow.poll_nonce {
        fields.push(("nonce", nonce.clone()));
        if let Some(verifier) = &flow.code_verifier {
            fields.push(("verifier", verifier.clone()));
        }
        fields.push(("challenge_method", "S256".to_owned()));
    }
    use gateway_plugin_registry::providers::LoginBody;
    // `device_login_poll` sends the string it is given, so the body is built as a
    // string here and the content type is declared to match it. A form body must not
    // be JSON-wrapped: the form parser on the other side reads `"device_code=…"` as
    // a single key name.
    let encoded = match flow.body_encoding {
        LoginBody::Form => fields
            .iter()
            .map(|(key, value)| format!("{key}={}", urlencoding(value)))
            .collect::<Vec<_>>()
            .join("&"),
        // Query and JSON both take the values as a JSON object; a query-encoded
        // platform ignores the body entirely, which is why it gets `{}`.
        LoginBody::Query => "{}".to_owned(),
        LoginBody::Json => {
            // AWS spells the same fields in camelCase on the poll too.
            let camel = |key: &str| -> String {
                if !flow.camel_case_fields {
                    return key.to_owned();
                }
                let mut out = String::with_capacity(key.len());
                let mut upper = false;
                for ch in key.chars() {
                    if ch == '_' {
                        upper = true;
                    } else if upper {
                        out.extend(ch.to_uppercase());
                        upper = false;
                    } else {
                        out.push(ch);
                    }
                }
                out
            };
            Value::Object(
                fields
                    .iter()
                    .map(|(key, value)| (camel(key), Value::String(value.clone())))
                    .collect(),
            )
            .to_string()
        }
    };
    let poll_content_type = match flow.body_encoding {
        LoginBody::Form => Some("application/x-www-form-urlencoded"),
        LoginBody::Json => Some("application/json"),
        LoginBody::Query => None,
    };
    if let Some(content_type) = poll_content_type {
        owned_headers.push(("content-type".to_owned(), content_type.to_owned()));
    }
    let headers: Vec<(&str, &str)> = owned_headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    // Qoder and WorkBuddy poll with a GET and the grant in the query string; the
    // RFC 8628 platforms POST a body. `body_encoding = "query"` and
    // `poll_method = "get"` are two spellings of that same fact, so either selects
    // the query form here.
    let get_poll = matches!(
        flow.body_encoding,
        gateway_plugin_registry::providers::LoginBody::Query
    ) || matches!(
        flow.poll_method,
        gateway_plugin_registry::providers::LoginPollMethod::Get
    );
    let (method, target, body) = if get_poll {
        let mut url = url::Url::parse(&flow.token_endpoint)
            .map_err(|_| "login poll endpoint invalid".to_owned())?;
        {
            let mut query = url.query_pairs_mut();
            for (key, value) in &fields {
                query.append_pair(key, value);
            }
        }
        (reqwest::Method::GET, url.to_string(), None)
    } else {
        (
            reqwest::Method::POST,
            flow.token_endpoint.clone(),
            Some(encoded.as_str()),
        )
    };
    let (status, text) = state
        .relay
        .device_login_poll(&target, method, &headers, body)
        .await
        .map_err(|error| error.code.clone())?;
    // "Not yet" is the platform's own vocabulary, declared per provider: Qoder
    // answers 404, MiniMax 400 with authorization_pending, the rest 200. Judging
    // that here is why the poll can be generic while still correct.
    //
    // A QR flow reports its state in the body rather than the status, so it is
    // judged with its own rule: a 200 saying "expired" is not waiting, it is over.
    if flow.qr {
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if let Some(outcome) = outcome_from(&body, flow) {
            return Ok(Some(outcome));
        }
        if crate::device_flow::qr_is_pending(status, &body, flow.pending) {
            return Ok(None);
        }
        return Err(format!("qr login ended without a token (status {status})"));
    }
    if flow.pending.is_pending(status, &text) {
        // Even a "waiting" answer may carry a token on some platforms, so parse
        // first and only report waiting if there is nothing to consume.
        if let Ok(body) = serde_json::from_str::<Value>(&text) {
            if let Some(outcome) = outcome_from(&body, flow) {
                return Ok(Some(outcome));
            }
        }
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(format!("login poll rejected with {status}"));
    }
    let body: Value =
        serde_json::from_str(&text).map_err(|_| "login poll body invalid".to_owned())?;
    outcome_from(&body, flow)
        .map(Some)
        .ok_or_else(|| "login poll returned no token".to_owned())
}

fn outcome_from(body: &Value, flow: &ProviderFlow) -> Option<Outcome> {
    let _ = flow;
    crate::device_flow::read_token(body).map(|access_token| Outcome {
        access_token,
        refresh_token: crate::device_flow::read_refresh(body),
        domain: crate::device_flow::read_domain(body),
    })
}

async fn begin_workbuddy(state: &GatewayContext) -> Result<(String, String), ApiError> {
    let url = format!(
        "{}{}?platform={}",
        platform_base(),
        WorkBuddyConnector::AUTH_STATE_PATH,
        WorkBuddyConnector::PLATFORM_PARAM
    );
    let body = state
        .relay
        .device_login_request(
            &url,
            reqwest::Method::POST,
            &[
                ("Origin", WorkBuddyConnector::ORIGIN),
                ("Referer", &format!("{}/", WorkBuddyConnector::ORIGIN)),
                ("User-Agent", WorkBuddyConnector::CLI_UA),
            ],
            Some("{}"),
        )
        .await
        .map_err(|_| ApiError::new(502, "LOGIN_START_FAILED"))?;
    let auth_state = body
        .pointer("/data/state")
        .or_else(|| body.get("state"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::new(502, "LOGIN_START_FAILED"))?
        .to_owned();
    let auth_url = body
        .pointer("/data/authUrl")
        .or_else(|| body.get("authUrl"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            format!(
                "{}/login?platform={}&state={}",
                WorkBuddyConnector::ORIGIN,
                WorkBuddyConnector::PLATFORM_PARAM,
                auth_state
            )
        });
    // The URL is shown to the operator, so it must be the platform's, never
    // something an upstream response could point elsewhere.
    if !auth_url.starts_with(WorkBuddyConnector::ORIGIN) {
        return Err(ApiError::new(502, "LOGIN_START_FAILED"));
    }
    Ok((auth_state, auth_url))
}

/// Poll the platform for a token. `Ok(None)` means "not yet".
async fn fetch_workbuddy_token(
    state: &GatewayContext,
    auth_state: &str,
) -> Result<Option<Outcome>, String> {
    let url = format!(
        "{}{}?state={}",
        platform_base(),
        WorkBuddyConnector::AUTH_TOKEN_PATH,
        auth_state
    );
    let body = state
        .relay
        .device_login_request(
            &url,
            reqwest::Method::GET,
            &[
                ("Origin", WorkBuddyConnector::ORIGIN),
                ("Referer", &format!("{}/", WorkBuddyConnector::ORIGIN)),
                ("User-Agent", WorkBuddyConnector::CLI_UA),
            ],
            None,
        )
        .await
        .map_err(|_| "login request failed".to_owned())?;
    let token = body
        .pointer("/data/accessToken")
        .or_else(|| body.get("accessToken"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 8192);
    let Some(token) = token else {
        // No token yet: the operator has not finished logging in.
        return Ok(None);
    };
    let domain = body
        .pointer("/data/domain")
        .or_else(|| body.get("domain"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 255)
        .map(str::to_owned);
    Ok(Some(Outcome {
        access_token: token.to_owned(),
        // This lane issues no renewal token: when it dies the operator logs in
        // again, which the console can drive.
        refresh_token: None,
        domain,
    }))
}

/// Persist the obtained token as a subscription account.
///
/// The credential is stored as a static token: this platform has no refresh
/// endpoint, so renewal means running the login again. Recording it as what it
/// is (re-login required on expiry) is more honest than pretending it renews.
async fn create_account(
    state: &GatewayContext,
    entry: &Pending,
    outcome: &Outcome,
) -> Result<Value, ApiError> {
    create_account_at(state, &entry.platform, &entry.name, outcome).await
}

/// Store a credential as an account.
///
/// Split out from [`create_account`] because the password flow finishes inside the
/// start request: it has no `Pending` entry to pass in, but the account it writes must
/// be identical to what a polled flow produces.
async fn create_account_at(
    state: &GatewayContext,
    platform: &str,
    name: &str,
    outcome: &Outcome,
) -> Result<Value, ApiError> {
    let account_id = new_id("sub_");
    let credential = gateway_domain::StoredSubscriptionCredential {
        platform: platform.to_owned(),
        access_token: outcome.access_token.clone(),
        refresh_token: outcome.refresh_token.clone(),
        // The platform does not report a lifetime; the main project observed
        // about 27 days. Recording no expiry would hide that the token does
        // die, so nothing is claimed here and the operator re-logs in when the
        // upstream starts refusing.
        expires_at: None,
        token_endpoint: None,
        client_id: None,
        client_secret: None,
        // The account's domain travels in `scope`: it is not a secret, it must
        // reach the request as `X-Domain`, and reusing the existing slot avoids
        // one more field whose only user is one platform.
        scope: outcome.domain.clone(),
        allow_private: false,
        token_json: false,
    };
    let encrypted = state
        .vault
        .encrypt(
            &serde_json::to_string(&credential)
                .map_err(|_| ApiError::new(500, "LOGIN_CREDENTIAL_INVALID"))?,
            &account_id,
        )
        .map_err(ApiError::vault)?;
    let account = gateway_domain::SubscriptionAccount {
        id: account_id,
        platform: platform.to_owned(),
        name: name.to_owned(),
        status: "active".into(),
        expires_at: None,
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
    Ok(serde_json::to_value(&account).unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_entries_expire_and_cannot_be_replayed() {
        // The map's contract in one place: an entry older than the TTL is
        // indistinguishable from a missing one, and consuming removes it.
        let flows = LoginFlows::default();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let id = flows
                .insert(Pending {
                    created: Instant::now(),
                    platform: PLATFORM_WORKBUDDY.into(),
                    state: "s".into(),
                    auth_url: format!("{}/x", WorkBuddyConnector::ORIGIN),
                    name: "acct".into(),
                    outcome: None,
                    provider: None,
                })
                .await
                .unwrap();
            assert!(matches!(flows.claim(&id).await, Some(Some(_))));
            flows.release(&id).await;
            assert!(flows.consume(&id).await.is_some());
            // Second consume: gone, so a replayed poll cannot mint another
            // account from the same grant.
            assert!(flows.consume(&id).await.is_none());
            assert!(flows.claim(&id).await.is_none());
        });
    }

    #[test]
    fn pending_list_is_bounded() {
        let flows = LoginFlows::default();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            for index in 0..MAX_PENDING {
                flows
                    .insert(Pending {
                        created: Instant::now(),
                        platform: PLATFORM_WORKBUDDY.into(),
                        state: format!("s{index}"),
                        auth_url: format!("{}/x", WorkBuddyConnector::ORIGIN),
                        name: "acct".into(),
                        outcome: None,
                        provider: None,
                    })
                    .await
                    .unwrap();
            }
            let overflow = flows
                .insert(Pending {
                    created: Instant::now(),
                    platform: PLATFORM_WORKBUDDY.into(),
                    state: "over".into(),
                    auth_url: format!("{}/x", WorkBuddyConnector::ORIGIN),
                    name: "acct".into(),
                    outcome: None,
                    provider: None,
                })
                .await;
            assert!(overflow.is_err(), "the pending map must stay bounded");
        });
    }

    #[tokio::test]
    async fn only_one_caller_can_exchange_a_flow_at_a_time() {
        // The bug this guards: two polls both read the entry, both exchange the
        // same one-shot grant, and the loser either wastes it or invalidates the
        // winner's token. `claim` must hand the flow to exactly one caller.
        let flows = LoginFlows::default();
        let id = flows
            .insert(Pending {
                created: Instant::now(),
                platform: PLATFORM_WORKBUDDY.to_owned(),
                state: "state-1".into(),
                auth_url: format!("{}/x", WorkBuddyConnector::ORIGIN),
                name: "acct".into(),
                outcome: None,
                provider: None,
            })
            .await
            .unwrap();
        let first = flows.claim(&id).await;
        assert!(matches!(first, Some(Some(_))), "first claim must win");
        // A concurrent poll cannot claim while the first is exchanging.
        let second = flows.claim(&id).await;
        assert!(matches!(second, Some(None)), "second claim must be refused");
        // Releasing lets the next poll try again, so a failed exchange is not a
        // permanent wedge.
        flows.release(&id).await;
        let third = flows.claim(&id).await;
        assert!(matches!(third, Some(Some(_))), "claim must be retryable");
    }
}
