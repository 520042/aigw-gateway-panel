//! Subscription accounts: credentials that renew themselves.
//!
//! A subscription account is an identity whose credential may expire and be
//! renewed (OAuth2 refresh) or a static pasted credential with a known expiry.
//! The platform list is deliberately open: the first supported connector is a
//! **generic OAuth2 endpoint the user names explicitly** — no platform is
//! presumed supported until its real authorisation flow has been verified
//! against the actual service.

use serde::{Deserialize, Serialize};

/// Platform connector kinds this build ships.
///
/// `oauth2` and `static_token` are generic: the operator supplies every
/// endpoint. `claude_code` is a **preset connector** for a real platform whose
/// authorization flow has been verified against a reference implementation —
/// its endpoints, client id and scopes are fixed here instead of being typed
/// in by the operator, which is what makes it a platform connector rather than
/// a generic one.
pub const PLATFORM_OAUTH2: &str = "oauth2";
pub const PLATFORM_STATIC: &str = "static_token";
pub const PLATFORM_CLAUDE_CODE: &str = "claude_code";

/// WorkBuddy / CodeBuddy: an upstream that only serves its own client.
///
/// This is the client-only-upstream shape (see `REQUIREMENTS.md` §1.1): the
/// platform issues a login token through *its own* device-authorization
/// endpoints, which the gateway calls directly over HTTPS. **No client program
/// is involved** — that is exactly why this can run on a server.
pub const PLATFORM_WORKBUDDY: &str = "workbuddy";

/// Fixed parameters of the WorkBuddy device-authorization connector.
///
/// Source of truth: the main project's `aigw2/providers/wb-gateway.toml` and
/// `crates/aigw-relay/src/auth_login.rs`, which perform this flow against the
/// real service. The three headers are not optional: the platform's gateway
/// (APISIX) rejects a request that does not look like its own CLI.
pub struct WorkBuddyConnector;

impl WorkBuddyConnector {
    /// Origin the login UI and the token endpoints live on.
    pub const ORIGIN: &'static str = "https://www.workbuddy.cn";
    /// API host for both the login exchange and chat traffic.
    pub const API_BASE: &'static str = "https://copilot.tencent.com";
    /// Begins an authorization: returns `state` and a URL the user opens.
    pub const AUTH_STATE_PATH: &'static str = "/v2/plugin/auth/state";
    /// Polled until the user finishes; returns the access token and its domain.
    pub const AUTH_TOKEN_PATH: &'static str = "/v2/plugin/auth/token";
    /// What the platform expects a CLI to identify itself as.
    pub const CLI_UA: &'static str = "CLI/2.63.2 CodeBuddy/2.63.2";
    /// The `platform` query parameter selecting the WorkBuddy product line.
    pub const PLATFORM_PARAM: &'static str = "workbuddy";
    /// Chat path on the API host. Streaming only.
    pub const CHAT_PATH: &'static str = "v2/chat/completions";
}

/// Cline (WorkOS device code, then a Cline-specific exchange).
///
/// Cline authenticates through WorkOS's standard RFC 8628 device flow, but the
/// WorkOS token is not what Cline's API accepts: it must first be exchanged at
/// Cline's own `/auth/register` endpoint. That extra step is why this is a
/// platform connector rather than the generic device-code flow.
///
/// Source of truth: the main project's `aigw2/crates/aigw-relay/src/auth_login.rs`
/// (`cline_start` / `cline_register`) and `_refs/luawei1-cline2api`.
pub const PLATFORM_CLINE: &str = "cline";

pub struct ClineConnector;

impl ClineConnector {
    /// WorkOS public client id used by the Cline distribution.
    pub const WORKOS_CLIENT_ID: &'static str = "client_01K3A541FN8TA3EPPHTD2325AR";
    /// Where a device authorization starts.
    pub const DEVICE_URL: &'static str = "https://api.workos.com/user_management/authorize/device";
    /// Where the device code is redeemed for a WorkOS token.
    pub const AUTHENTICATE_URL: &'static str =
        "https://api.workos.com/user_management/authenticate";
    /// Cline's own API base, which is what requests are actually sent to.
    pub const API_BASE: &'static str = "https://api.cline.bot/api/v1";
    /// Exchanges a WorkOS token pair for Cline's own token pair.
    pub const REGISTER_PATH: &'static str = "/auth/register";
    /// The grant type RFC 8628 defines for polling.
    pub const DEVICE_GRANT: &'static str = "urn:ietf:params:oauth:grant-type:device_code";
    /// The platform rate-limits polling below this interval.
    pub const MIN_POLL_SECS: u64 = 5;
}

/// Fixed parameters of the Claude Code subscription connector.
///
/// Source of truth: `_refs/Wei-Shaw-sub2api` (`backend/internal/pkg/oauth`,
/// `repository/claude_oauth_service.go`), which performs a real
/// authorization-code + PKCE exchange and refresh against these endpoints.
pub struct ClaudeCodeConnector;

impl ClaudeCodeConnector {
    /// Browser authorization endpoint (the `code=true` marker makes the
    /// provider show the code for manual copy instead of redirecting).
    pub const AUTHORIZE_URL: &'static str = "https://claude.com/cai/oauth/authorize";
    pub const TOKEN_URL: &'static str = "https://platform.claude.com/v1/oauth/token";
    /// The redirect this client is registered with. It is NOT a gateway URL:
    /// the provider renders the code there for the user to paste back.
    pub const REDIRECT_URI: &'static str = "https://platform.claude.com/oauth/code/callback";
    pub const CLIENT_ID: &'static str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
    /// Browser-flow scopes (includes `org:create_api_key`). The narrower
    /// inference-only scope is not enough to obtain a usable session.
    pub const SCOPE: &'static str = "org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload";
    /// Upstream API base for inference once a token is obtained.
    pub const API_BASE: &'static str = "https://api.anthropic.com/v1";

    /// How this platform's token endpoint wants its request body.
    ///
    /// The reference implementation posts `application/json` for both the code
    /// exchange and the refresh, not the RFC 6749 form encoding a generic
    /// connector uses. Sending the wrong encoding is the kind of difference that
    /// only shows up against the real platform, so each preset states it.
    pub const TOKEN_JSON: bool = true;
}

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

/// The installed package that owns an account's renewal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageAuthRef {
    pub name: String,
    pub version: String,
    pub provider_id: String,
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
    /// Whether this platform's token endpoint wants a JSON body rather than the
    /// RFC 6749 form encoding. Stored per account (not per platform kind) so the
    /// refresh path reproduces exactly what the code exchange used, and so an
    /// account created before this field existed keeps working by defaulting to
    /// form encoding.
    #[serde(default)]
    pub token_json: bool,
    /// The account's own chat host, when the sign-in resolved one (an enterprise
    /// VPC instance, a dedicated domain, QwenWork's flagship). The public site's
    /// `base_url` must never receive an enterprise token: magpie's `siteOf` rebuilds
    /// the site from the account, and this is the gateway's equivalent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_host: Option<String>,
    /// The account's identity (userinfo) host, resolved the same way. Qoder's
    /// identity hop lives on the openapi host, which differs per site/instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_host: Option<String>,
    /// The uid the identity hop returned at sign-in. The COSY signature covers it;
    /// storing it avoids a second identity round-trip on every request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    /// The device token, kept when it differs from the chat credential (a job
    /// token was traded for it). Identity and account pages are read with the
    /// device token, not the job token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_token: Option<String>,
    /// Extra JSON fields the device renewal body must carry (QwenWork `target:"c"`).
    /// Stored per account so a refresh reproduces the exact shape the site wants.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub refresh_extra: std::collections::BTreeMap<String, String>,
    /// Fixed client headers the site demands on every openapi call, including the
    /// renewal (QwenWork's X-QwenWork-* group). Protocol constants, not credentials.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub client_headers: std::collections::BTreeMap<String, String>,
    /// The full `getAuth` object a package-owned sign-in produced, verbatim.
    ///
    /// A package's `auth.loader` reads whichever shape its own sign-in wrote
    /// (`{type:"api",key}` for an API key, `{type:"oauth",access,refresh,…}` for a
    /// browser/device flow), so the gateway keeps the object instead of reducing
    /// it to one token. Accounts created by the first-party flows leave it empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_auth: Option<serde_json::Value>,
    /// The installed package that produced this account, when a package-owned
    /// sign-in did. Its own `auth.refresh` is the only thing that can renew the
    /// credential, so the ref travels with the secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_ref: Option<PackageAuthRef>,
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

/// Whether an account of this platform renews itself.
///
/// This is the single source of truth for "may I refresh this?": the proactive
/// refresh before a call, the retry after an upstream 401, the manual refresh
/// endpoint and the console's refresh button all consult it. Keeping it in one
/// place is what stops a platform from being refresh-capable in the vault layer
/// but frozen everywhere the decision is actually made.
pub fn platform_is_refreshable(platform: &str) -> bool {
    // A platform that issues a renewable job token (Qoder and its sites) stores
    // the renewal endpoint on the credential; the generic refresh path spends
    // the refresh token there. The vault still requires a refresh token to be
    // present, so a device-only account without one is never "refreshable".
    matches!(
        platform,
        PLATFORM_OAUTH2
            | PLATFORM_CLAUDE_CODE
            | "apk-qoder"
            | "qoder-cn"
            | "qoder-team"
            | "apk-qwenwork"
            | "qwenwork-enterprise"
            | "web-qoder"
    )
}

impl StoredSubscriptionCredential {
    pub fn refreshable(&self) -> bool {
        // Preset platform connectors renew exactly like the generic one; the
        // only difference is where their endpoints came from. A refresh token
        // is still required — nothing can be renewed without one.
        platform_is_refreshable(&self.platform) && self.refresh_token.is_some()
    }
}
