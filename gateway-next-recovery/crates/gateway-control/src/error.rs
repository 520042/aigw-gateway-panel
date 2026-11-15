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
}
impl ApiError {
    pub fn new(status: u16, code: &str) -> Self {
        Self {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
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
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}
