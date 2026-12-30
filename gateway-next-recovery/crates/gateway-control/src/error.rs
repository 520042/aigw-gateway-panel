use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use gateway_contracts::{ErrorBody, ErrorDetail};
use gateway_domain::new_id;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub body: ErrorBody,
    pub(crate) logged_by_journal: bool,
}
impl ApiError {
    pub fn new(status: u16, code: &str) -> Self {
        Self {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            logged_by_journal: false,
            body: ErrorBody {
                error: ErrorDetail {
                    code: code.into(),
                    message: code.into(),
                    request_id: new_id("err_"),
                    retryable: status == 429 || status >= 500,
                },
            },
        }
    }
    pub fn request(mut self, id: &str) -> Self {
        self.body.error.request_id = id.into();
        self
    }
    /// Replace the human-readable sentence, keeping the stable code.
    ///
    /// `code` is what clients branch on; `message` is what a person reads. They were
    /// the same string, which meant a stable code came with no explanation at all.
    /// Used where the platform has stated its own reason — a spent quota, an account
    /// that must sign in — because that sentence is more useful than any code the
    /// gateway could invent.
    ///
    /// Bounded and control-character-stripped first: the text comes from an upstream
    /// this gateway does not control, and it ends up in a JSON body a browser renders.
    pub fn detail(mut self, message: &str) -> Self {
        let clean: String = message
            .chars()
            .filter(|ch| !ch.is_control())
            .take(300)
            .collect();
        if !clean.trim().is_empty() {
            self.body.error.message = clean;
        }
        self
    }
    pub fn storage<T>(_: T) -> Self {
        Self::new(500, "STORAGE_ERROR")
    }
    pub fn vault<T>(_: T) -> Self {
        Self::new(503, "VAULT_UNAVAILABLE")
    }
}
impl From<gateway_relay::RelayError> for ApiError {
    fn from(error: gateway_relay::RelayError) -> Self {
        // Carry the relay's own retryability: it knows whether the upstream
        // could have executed the request (a 403 or a refused credential is
        // final, and re-deriving it from the HTTP status would mark those
        // retryable again).
        let mut converted = Self::new(error.status, &error.code);
        converted.body.error.retryable = error.retryable;
        converted
    }
}
impl ApiError {
    /// The client entry's error response, carrying `X-Magpie-Sign-In` when the
    /// failure says something about the **account's sign-in**.
    ///
    /// Magpie's plugins answer this header themselves; the gateway derives it
    /// from the classification it already makes:
    ///
    ///   * `expired` — the credential was refused (401 after the one refresh);
    ///   * `kept` — the account is fine and the *model* is not served / not
    ///     permitted, so a client must not throw the sign-in away;
    ///   * absent — anything else, including transport failures, where the
    ///     gateway genuinely does not know.
    ///
    /// A mid-stream failure cannot carry it: the headers are already sent.
    pub fn with_sign_in(self) -> Response {
        let sign_in = match self.body.error.code.as_str() {
            "upstream_authentication_failed" => Some("expired"),
            "upstream_model_unserved" | "upstream_forbidden" => Some("kept"),
            _ => None,
        };
        let mut response = self.into_response();
        if let Some(value) = sign_in {
            response.headers_mut().insert(
                "x-magpie-sign-in",
                axum::http::HeaderValue::from_static(value),
            );
        }
        response
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let retry_after = matches!(
            self.body.error.code.as_str(),
            "UPSTREAM_CONCURRENCY_EXHAUSTED" | "UPSTREAM_QUEUE_TIMEOUT"
        );
        let mut response = (self.status, Json(self.body)).into_response();
        if retry_after {
            response
                .headers_mut()
                .insert("retry-after", axum::http::HeaderValue::from_static("1"));
        }
        response
    }
}
