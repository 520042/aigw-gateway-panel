//! `GET /v1/magpie/accounts`: the accounts a caller may pin.
//!
//! Magpie exposes this so an agent (or a plugin's own "test this account" page)
//! can list what it may choose from and then send `X-Magpie-Account` with one of
//! the `pin` values. The gateway's equivalent inventory is its connections:
//!
//!   * a connection bound to a subscription account is that **account**;
//!   * a connection holding its own credential is a **key** (named by its
//!     connection id — never the secret);
//!   * the anonymous lane is `none`.
//!
//! Nothing here returns a credential: `id`, `pin`, `kind`, `label`, `user`,
//! `plan` and `on`, exactly the fields magpie lists, with `user`/`plan` absent
//! because this gateway has no such facts to report.
use crate::{ApiError, GatewayContext};
use axum::{extract::State, http::HeaderMap, Json};
use gateway_domain::ProviderConnection;
use serde_json::{json, Value};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AccountPin {
    provider: Option<String>,
    id: String,
}

impl AccountPin {
    /// An invalid or conflicting pin must not turn into an unpinned request.
    pub(crate) fn read(headers: &HeaderMap) -> Result<Option<Self>, ApiError> {
        let read = |name| -> Result<Option<Self>, ApiError> {
            let invalid = || ApiError::new(400, "INVALID_ACCOUNT_PIN");
            let mut values = headers.get_all(name).iter();
            let Some(value) = values.next() else {
                return Ok(None);
            };
            let value = value.to_str().map_err(|_| invalid())?.trim();
            if values.next().is_some() || value.len() > 128 {
                return Err(invalid());
            }
            let valid = |part: &str| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_graphic() && !b"/,".contains(&byte))
            };
            let (provider, id) = match value.split_once('/') {
                Some((provider, id)) if valid(provider) && valid(id) => {
                    (Some(provider.to_owned()), id)
                }
                None if valid(value) => (None, value),
                _ => return Err(invalid()),
            };
            Ok(Some(Self {
                provider,
                id: id.to_owned(),
            }))
        };
        match (read("x-magpie-account")?, read("x-gateway-account")?) {
            (Some(a), Some(b)) if a != b => Err(ApiError::new(400, "ACCOUNT_PIN_CONFLICT")),
            (a, b) => Ok(a.or(b)),
        }
    }

    pub(crate) fn matches(&self, connection: &ProviderConnection) -> bool {
        self.provider
            .as_deref()
            .is_none_or(|provider| provider == connection.provider_id)
            && self.id
                == connection
                    .credential_ref
                    .as_deref()
                    .unwrap_or(&connection.id)
    }

    pub(crate) fn unavailable() -> ApiError {
        ApiError::new(409, "ACCOUNT_PIN_UNAVAILABLE")
    }
}

pub async fn accounts(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let accounts = state
        .store
        .subscription_accounts()
        .map_err(ApiError::storage)?;
    let connections = state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?;
    let mut entries: Vec<Value> = Vec::new();
    for account in &accounts {
        // The provider this account signs in to, read from the connection it is
        // bound to. An unbound account still belongs to its connector kind.
        let provider = connections
            .iter()
            .find(|connection| connection.credential_ref.as_deref() == Some(account.id.as_str()))
            .map(|connection| connection.provider_id.clone())
            .unwrap_or_else(|| account.platform.clone());
        entries.push(json!({
            "id": account.id,
            "pin": format!("{provider}/{}", account.id),
            "kind": "account",
            "label": account.name,
            // This gateway knows an account's connector and status, not a vendor
            // login name or a plan tier. Leaving them out is honest; inventing
            // them would be worse than absent.
            "user": Value::Null,
            "plan": Value::Null,
            "on": matches!(account.status.as_str(), "active" | "expiring"),
        }));
    }
    for connection in &connections {
        // A connection bound to an account was listed above; listing it again as
        // a key would invite a pin that means something else.
        if connection.credential_ref.is_some() {
            continue;
        }
        let kind = match connection.auth_kind.as_str() {
            "none" => "none",
            _ => "key",
        };
        if kind == "key" && !crate::routes::connection_has_credential(&state, connection) {
            // Advertised as usable only when the credential is actually present:
            // a pin that cannot work is not an option.
            continue;
        }
        entries.push(json!({
            "id": connection.id,
            "pin": format!("{}/{}", connection.provider_id, connection.id),
            "kind": kind,
            "label": connection.display_name,
            "user": Value::Null,
            "plan": Value::Null,
            "on": connection.enabled,
        }));
    }
    Ok(Json(json!({ "accounts": entries })))
}
