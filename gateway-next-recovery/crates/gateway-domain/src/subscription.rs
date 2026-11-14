//! Subscription accounts: credentials that renew themselves.
//!
//! A subscription account is an identity whose credential may expire and be
//! renewed (OAuth2 refresh) or a static pasted credential with a known expiry.
//! The platform list is deliberately open: the first supported connector is a
//! **generic OAuth2 endpoint the user names explicitly** — no platform is
//! presumed supported until its real authorisation flow has been verified
//! against the actual service.

use serde::{Deserialize, Serialize};

/// Platform connector kinds this build ships. Expanding this list requires a
/// verified authorisation flow for the added platform, not just a guess.
pub const PLATFORM_OAUTH2: &str = "oauth2";
pub const PLATFORM_STATIC: &str = "static_token";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionAccount {
    pub id: String,
    /// Connector kind: `oauth2` (refreshable) or `static_token`.
    pub platform: String,
    pub name: String,
    /// `active` | `expiring` | `expired` | `invalid` | `unknown`.
    /// Derived from expiry and refresh results, never from a probe.
    pub status: String,
    pub expires_at: Option<u64>,
    pub last_refresh_at: Option<u64>,
    pub last_refresh_error: Option<String>,
    /// How many enabled sources currently draw credentials from this account.
    pub linked_sources: usize,
    /// Ids of every source linked to this account (any enabled state), so the
    /// console can show and edit the mapping without a second endpoint.
    #[serde(default)]
    pub linked_source_ids: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubscriptionInput {
    pub platform: String,
    pub name: String,
    /// Private-network opt-in for the token endpoint (admin-only setting).
    #[serde(default)]
    pub allow_private: bool,
    pub credential: SubscriptionCredentialInput,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SubscriptionCredentialInput {
    #[serde(rename = "oauth2")]
    OAuth2 {
        /// Absolute HTTPS (or explicitly allowed private) token endpoint URL.
        token_endpoint: String,
        client_id: String,
        #[serde(default)]
        client_secret: Option<String>,
        refresh_token: String,
        #[serde(default)]
        scope: Option<String>,
    },
    StaticToken {
        token: String,
        #[serde(default)]
        expires_at: Option<u64>,
    },
}

/// The full credential state stored encrypted in the vault. Never leaves the
/// host: the API only ever exposes `SubscriptionAccount` metadata above.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredSubscriptionCredential {
    pub platform: String,
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at: Option<u64>,
    // OAuth2 connector parameters, kept so a refresh needs no extra input.
    #[serde(default)]
    pub token_endpoint: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    /// The token endpoint's private-network opt-in, stored beside the URL it
    /// governs so a refresh cannot be redirected past the original policy.
    #[serde(default)]
    pub allow_private: bool,
}

/// Result of a refresh attempt, used for both singleflight participants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshOutcome {
    Renewed,
    /// Another task refreshed this account moments ago; caller reuses it.
    AlreadyFresh,
    /// The connector cannot renew (static token).
    NotRefreshable,
}

impl StoredSubscriptionCredential {
    pub fn refreshable(&self) -> bool {
        self.platform == PLATFORM_OAUTH2 && self.refresh_token.is_some()
    }
}
