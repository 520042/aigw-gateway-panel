//! A device-authorization flow driven by a catalogue entry.
//!
//! Every platform answers the same three questions differently, and the differences
//! are recorded in the reference corpus rather than guessed here:
//!
//! * **Where does the grant come from?** A POST to the platform's own endpoint,
//!   which returns a device code, a user code and a verification URL.
//! * **What does "not yet" look like?** Qoder answers HTTP 404; MiniMax answers 400
//!   with `authorization_pending`; Cline and WorkBuddy answer 200 with an empty
//!   body. A single generic poller gets two of the three wrong, so the answer is a
//!   declared property (`DevicePending`) instead of an assumption.
//! * **What must the poll carry?** WorkBuddy rejects an authenticated-looking poll
//!   and requires four suppression headers; it also identifies the flow by a state
//!   in the URL rather than a body field.
//!
//! This module implements the shape that fits the catalogue. It does not replace
//! the platform-specific WorkBuddy and Cline paths yet — those carry behaviour this
//! shape cannot express (a state-only poll, a second exchange host) — but it is
//! what a newly catalogued device platform uses, and what the two existing ones
//! will move onto once their quirks are expressed as parameters rather than code.
use gateway_plugin_registry::providers::LoginParams;
use serde_json::Value;

/// How a poll reports "keep waiting".
///
/// Mirrors `providers::DevicePending`, kept separate so this module does not
/// depend on the registry crate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pending {
    /// HTTP 200 with no token yet.
    Status200,
    /// HTTP 404 means keep waiting.
    Status404,
    /// HTTP 400 carrying `authorization_pending`.
    Status400,
    /// Either of the above: the platform's own client accepts both.
    Status200Or400,
    /// HTTP 200 with a platform-specific "not ready" code in the body.
    Status200Code,
}

impl Pending {
    /// Convert from the manifest's declared value.
    ///
    /// Taken as the registry enum rather than a string so a manifest cannot spell
    /// a pending policy this code does not implement.
    pub fn from_pending(value: gateway_plugin_registry::providers::DevicePending) -> Self {
        use gateway_plugin_registry::providers::DevicePending as Declared;
        match value {
            Declared::Status200 => Self::Status200,
            Declared::Status404 => Self::Status404,
            Declared::Status400Pending => Self::Status400,
            Declared::Status200Or400Pending => Self::Status200Or400,
            Declared::Status200CodePending => Self::Status200Code,
        }
    }

    /// Whether a response means "not yet" rather than an error.
    pub fn is_pending(self, status: u16, body: &str) -> bool {
        match self {
            Self::Status404 => status == 404,
            Self::Status400 => status == 400 && body.contains("authorization_pending"),
            Self::Status200 | Self::Status200Or400 => {
                // 200 with no token is the ordinary waiting case. A 400 that says
                // authorization_pending is also waiting on some platforms, so it
                // is accepted here too — being permissive about "not yet" costs a
                // poll, whereas being strict aborts a login the operator finished.
                //
                // MiniMax additionally reports waiting as 200 with
                // `status: "pending"` in the body, which is neither an error nor a
                // token, so the 200 arm already covers it.
                status == 200 || (status == 400 && body.contains("authorization_pending"))
            }
            // WorkBuddy answers 200 in both cases: `code: 11217` while the operator
            // has not finished, `code: 0` with the token. A status-only rule would
            // either call a waiting login a failure or swallow the token.
            Self::Status200Code => {
                if status != 200 {
                    return false;
                }
                match serde_json::from_str::<Value>(body) {
                    Ok(body) => match body.get("code").and_then(Value::as_i64) {
                        // Success: the token is here, not waiting.
                        Some(0) => false,
                        // Any other explicit code is the platform saying "not yet".
                        Some(_) => true,
                        // No code field: waiting only if there is no payload either.
                        None => body.get("data").is_none(),
                    },
                    // Unparseable is not "waiting"; the caller decides what it means.
                    Err(_) => false,
                }
            }
        }
    }
}

/// What the platform handed back when the flow started.
#[derive(Debug, Clone)]
pub struct Started {
    /// The value the poll must present. Named `device_code` for RFC 8628
    /// platforms and `state` for WorkBuddy-style ones; the field is the same.
    pub poll_value: String,
    /// The URL the operator opens.
    pub authorize_url: String,
    /// A short code to type, when the platform issues one.
    pub user_code: Option<String>,
}

/// Read the first present key from a JSON body, checking the usual envelopes first.
///
/// Platforms wrap responses in `{"data": {...}}` or `{"result": {...}}`, or return
/// them flat, and which one is not worth a per-platform branch. GLM uses `result`;
/// Tencent and AWS use `data`.
fn pick<'a>(body: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        for base in [body.get("data"), body.get("result"), Some(body)] {
            if let Some(value) = base.and_then(|b| b.get(*key)).and_then(Value::as_str) {
                if !value.is_empty() {
                    return Some(value);
                }
            }
        }
    }
    None
}

/// Extract a start result from whatever shape the platform answered with.
pub fn read_start(body: &Value, params: &LoginParams) -> Option<Started> {
    // `state` covers WorkBuddy, whose flow is identified by a state string rather
    // than an RFC 8628 device code.
    let poll_value = pick(body, &["device_code", "deviceCode", "state"])?.to_owned();
    let user_code = pick(body, &["user_code", "userCode", "code"]).map(str::to_owned);
    let authorize_url = pick(
        body,
        &[
            "verification_uri",
            "verification_uri_complete",
            "verificationUri",
            "authUrl",
            "authorize_url",
            "authorizeUrl",
        ],
    )
    .map(str::to_owned)
    // Fall back to the catalogue's own login URL, which is a fact the manifest
    // states; inventing one from the response would be guessing.
    .or_else(|| params.redirect_uri.clone());
    Some(Started {
        poll_value,
        authorize_url: authorize_url?,
        user_code,
    })
}

/// Read an access token from a poll or exchange response.
pub fn read_token(body: &Value) -> Option<String> {
    pick(
        body,
        &[
            "access_token",
            "accessToken",
            "accessTokenValue",
            "token",
            "id_token",
        ],
    )
    .map(str::to_owned)
}

/// Read a renewal token, when the platform issues one.
pub fn read_refresh(body: &Value) -> Option<String> {
    pick(body, &["refresh_token", "refreshToken"]).map(str::to_owned)
}

/// Read the account's domain, when the platform scopes credentials to one.
pub fn read_domain(body: &Value) -> Option<String> {
    pick(body, &["domain", "user_domain", "enterprise_domain"]).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params() -> LoginParams {
        LoginParams {
            token_endpoint: Some("https://a.example/token".into()),
            ..Default::default()
        }
    }

    #[test]
    fn minimax_pending_shape_is_waiting() {
        // MiniMax answers `400 {"error":"authorization_pending"}` while the operator
        // has not finished (verified live 2026-11-21). If this maps to an error the
        // console reports a rejected poll for a login that is simply waiting.
        let declared = gateway_plugin_registry::providers::DevicePending::Status200Or400Pending;
        let pending = Pending::from_pending(declared);
        assert!(pending.is_pending(400, r#"{"error":"authorization_pending"}"#));
        assert!(pending.is_pending(200, r#"{"status":"pending"}"#));
        assert!(!pending.is_pending(400, r#"{"error":"access_denied"}"#));
    }

    #[test]
    fn a_flat_response_is_read() {
        let body = json!({
            "device_code": "dc-1", "user_code": "ABCD-1234",
            "verification_uri": "https://a.example/verify",
        });
        let started = read_start(&body, &params()).unwrap();
        assert_eq!(started.poll_value, "dc-1");
        assert_eq!(started.user_code.as_deref(), Some("ABCD-1234"));
        assert_eq!(started.authorize_url, "https://a.example/verify");
    }

    #[test]
    fn an_enveloped_response_is_read_the_same_way() {
        // WorkBuddy wraps everything in `data`; the reader must not care.
        let body = json!({"data": {"state": "s-1", "authUrl": "https://b.example/auth"}});
        let started = read_start(&body, &params()).unwrap();
        assert_eq!(started.poll_value, "s-1");
        assert_eq!(started.authorize_url, "https://b.example/auth");
    }

    #[test]
    fn a_start_without_an_authorize_url_is_refused() {
        // Guessing a login URL would send the operator somewhere the manifest never
        // named, so an absent URL is a failure rather than a fallback.
        let body = json!({"device_code": "dc-1"});
        assert!(read_start(&body, &params()).is_none());
    }

    #[test]
    fn the_three_pending_answers_are_distinguished() {
        // Qoder: 404 means keep waiting.
        assert!(Pending::Status404.is_pending(404, ""));
        assert!(!Pending::Status404.is_pending(200, ""));
        // MiniMax: 400 with authorization_pending means keep waiting.
        assert!(Pending::Status400.is_pending(400, "{\"error\":\"authorization_pending\"}"));
        assert!(!Pending::Status400.is_pending(400, "{\"error\":\"access_denied\"}"));
        // The common case.
        assert!(Pending::Status200.is_pending(200, "{}"));
        assert!(!Pending::Status200.is_pending(403, "{}"));
    }

    #[test]
    fn a_token_is_read_from_either_envelope() {
        assert_eq!(
            read_token(&json!({"access_token": "t"})).as_deref(),
            Some("t")
        );
        assert_eq!(
            read_token(&json!({"data": {"accessToken": "t2"}})).as_deref(),
            Some("t2")
        );
        assert!(read_token(&json!({"error": "nope"})).is_none());
    }
}

/// A QR login's start result.
///
/// A QR flow returns the image the operator scans rather than a URL to open, and
/// the value to poll is derived from the same response. Kept separate from
/// [`Started`] because the two flows differ in what the operator *does*, and
/// flattening them would make the console show an authorize link for a flow that
/// has none.
#[derive(Debug, Clone)]
pub struct QrStarted {
    /// Poll identifier; the platform's own ticket, not a secret.
    pub poll_value: String,
    /// PNG bytes, base64 as delivered. Rendered directly as a data URL.
    pub image_base64: String,
    /// An optional URL to also offer, for platforms that provide one alongside.
    pub authorize_url: Option<String>,
}

/// Read a QR start result from whatever shape the platform answered with.
///
/// The reference corpus records two shapes: a bare base64 PNG under `qrcode`
/// (Doubao) and a QR URL under `qrCodeUrl` that the console renders itself. Both
/// are accepted; a response with neither is a failure rather than an empty code.
pub fn read_qr_start(body: &Value) -> Option<QrStarted> {
    let poll_value = pick(
        body,
        &["token", "qr_token", "qrToken", "ticket", "session_id"],
    )?
    .to_owned();
    let image = pick(
        body,
        &["qrcode", "qr_code", "qrCode", "image_base64", "imageBase64"],
    )
    .map(str::to_owned);
    let url = pick(body, &["qrCodeUrl", "qr_url", "qrUrl", "authorize_url"]).map(str::to_owned);
    // A data URI is accepted too: some platforms return one ready to render.
    let image_base64 = image?;
    Some(QrStarted {
        poll_value,
        image_base64,
        authorize_url: url,
    })
}

/// Whether a QR poll answer still means "not scanned yet".
///
/// Unlike a device grant, a QR poll usually reports its state in the body rather
/// than the status code, so the declared `pending` only covers the status-code
/// half of the answer.
pub fn qr_is_pending(status: u16, body: &Value, declared: Pending) -> bool {
    if !declared.is_pending(status, &body.to_string()) {
        return false;
    }
    // A recognised state that says otherwise wins over the status code: a 200 with
    // `"status": "expired"` is not waiting, it is over.
    match pick(body, &["status", "state"]) {
        Some(state) => matches!(
            state,
            "pending" | "waiting" | "new" | "created" | "not_scanned" | "scanned"
        ),
        None => true,
    }
}
