//! Source catalogue: which platforms this gateway knows how to connect to.
//!
//! A plugin manifest answers "how does this protocol work". A provider answers a
//! different question: "this is a platform, here is where it lives, and here is
//! how a credential for it is obtained". The two were previously collapsed into
//! one id, which is why the console could not show a source's category or offer a
//! login button: neither fact existed anywhere.
//!
//! Two fields make the difference, and they are deliberately separate:
//!
//! * `group` — where the credential comes from. The three classes this project
//!   exists for (official key, subscription relay, client relay) plus two derived
//!   ones: free lanes (no credential, or a key that costs nothing) and custom
//!   (the operator's own endpoint). Folding a free lane into "official key" sends
//!   an operator looking for a key that does not exist.
//! * `login` — whether *the gateway* can obtain the credential. Listing a platform
//!   and being able to log into it are different facts, and a catalogue that
//!   conflates them promises something it cannot do.
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fmt,
    path::{Path, PathBuf},
};

/// Where a source's credential comes from.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderGroup {
    /// A platform-issued API key, used directly.
    Official,
    /// A subscription account authorized by OAuth, then relayed.
    Sub,
    /// Upstream serves only its own client; the gateway proxies that client's
    /// protocol using a client-issued login state.
    Client,
    /// A third-party charity relay: it does issue a key, but the key is not from
    /// the vendor and the service makes no availability promise.
    ///
    /// Separate from `Official` because the two answer different questions. An
    /// official key comes from the company that runs the models, so its quota,
    /// billing and support are contractual. A charity relay is someone else's
    /// shared endpoint: the credential is still real, but it can disappear, rate
    /// limit without notice, or forward a different model than it claims. Filing
    /// them together would make "official key" mean nothing.
    Charity,
    /// No credential at all: an anonymous lane or a keyless free pool.
    Free,
    /// The operator's own endpoint, not a known platform.
    Custom,
}

impl ProviderGroup {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Sub => "sub",
            Self::Client => "client",
            Self::Charity => "charity",
            Self::Free => "free",
            Self::Custom => "custom",
        }
    }

    /// Every group, in display order.
    ///
    /// One definition, used by `group_counts` and by the tests. A second
    /// hand-written list is how `Charity` was silently omitted from the counts
    /// while the providers themselves loaded fine: the catalogue looked complete
    /// and one group's number was simply missing.
    pub const ALL: [Self; 6] = [
        Self::Official,
        Self::Sub,
        Self::Client,
        Self::Charity,
        Self::Free,
        Self::Custom,
    ];

    /// Display order: the lane this gateway exists for, then adjacent abilities.
    pub const fn order(self) -> u8 {
        match self {
            Self::Official => 0,
            Self::Sub => 1,
            Self::Client => 2,
            // Charity before Free: a charity relay needs a key, so it is closer to
            // the official lane in what the operator has to do, while a free lane
            // needs nothing and is the last thing worth scanning.
            Self::Charity => 3,
            Self::Free => 4,
            Self::Custom => 5,
        }
    }
}

impl fmt::Display for ProviderGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a credential for this provider is obtained.
///
/// This is a description of the platform, not a promise that the flow is
/// implemented: `manual` exists precisely so a platform whose login this build
/// cannot drive is still listed honestly instead of being hidden.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginKind {
    /// Read a credential already present on this machine (a desktop client's own
    /// store). The gateway never drives the client.
    OneClick,
    /// The platform shows a QR code; the operator scans it.
    Qr,
    /// RFC 8628 device authorization or an equivalent poll-for-token flow.
    Device,
    /// Standard authorization-code redirect.
    ///
    /// Spelled `oauth` in a manifest. `rename_all = "snake_case"` would produce
    /// `o_auth`, which is not the word anyone writes, so this variant carries an
    /// explicit name.
    #[serde(rename = "oauth")]
    OAuth,
    /// The operator pastes a credential obtained themselves.
    Manual,
    /// The operator supplies their own account password, which the gateway encrypts
    /// with the platform's published key and exchanges for a session.
    ///
    /// This is the one flow where the gateway handles a password. It exists because a
    /// few platforms have no other programmatic path: iFlytek's Loomy issues an
    /// account-service RSA key and a server nonce, so a password can be exchanged for
    /// a session without a captcha (`_refs/Patrick130306-loomy2api/docs/PROTOCOL.md`
    /// §4.1). The password is used once inside the request and never stored — the
    /// session token is what the vault keeps.
    Password,
    /// No credential at all.
    None,
}

impl LoginKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OneClick => "one_click",
            Self::Qr => "qr",
            Self::Device => "device",
            Self::OAuth => "oauth",
            Self::Manual => "manual",
            Self::Password => "password",
            Self::None => "none",
        }
    }

    /// Whether the gateway can drive this flow itself.
    pub const fn is_driven(self) -> bool {
        matches!(self, Self::OneClick | Self::Qr | Self::Device | Self::OAuth)
    }
}

impl fmt::Display for LoginKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a device flow reports "not yet".
///
/// The corpus records four different answers to the same question — Qoder replies
/// 404, MiniMax replies 400 with `authorization_pending`, Cline replies 200 — so a
/// single generic poller would fail on three of them. It is a declared property
/// for the same reason `cumulative` is: it cannot be inferred from the response.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevicePending {
    /// HTTP 200 with an empty or pending-shaped body. The common case.
    #[default]
    Status200,
    /// HTTP 404 means keep waiting.
    Status404,
    /// HTTP 400 carrying `authorization_pending`.
    Status400Pending,
    /// Either shape: 200 with `status: "pending"`, or 400 with
    /// `error: "authorization_pending"`.
    ///
    /// MiniMax uses both depending on which service answers, and its own client
    /// accepts both. Recognising only the RFC 8628 shape raised an error before the
    /// operator had a chance to finish authorizing.
    #[serde(rename = "status200_or_400_pending")]
    Status200Or400Pending,
    /// HTTP 200 carrying a platform-specific "not ready" code in the body.
    ///
    /// WorkBuddy answers `200 {"code":11217,"msg":"login ing..."}` while the
    /// operator has not finished, and `200 {"code":0,…}` with the token. The status
    /// alone cannot decide which of the two it is.
    #[serde(rename = "status200_code_pending")]
    Status200CodePending,
}

/// Parameters a login flow needs, when the flow is one this build drives.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<String>,
    /// Endpoint that issues the device/user code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_authorization_endpoint: Option<String>,
    /// Endpoint the operator is redirected to for an authorization-code flow.
    /// Distinct from `login_url`, which is the marketing/docs page: this is the
    /// URL a `response_type=code` request is sent to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorize_endpoint: Option<String>,
    /// Endpoint that exchanges the grant for a token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_endpoint: Option<String>,
    #[serde(default)]
    pub pending: DevicePending,
    /// Headers the platform requires on its *poll* but not on chat. WorkBuddy
    /// rejects a poll that looks authenticated, so these are declared per source
    /// rather than invented by the client.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub poll_headers: Vec<String>,
    /// A redirect URI the platform pins to one exact value. Loomy returns an error
    /// page for any other, so it cannot be derived at runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_uri: Option<String>,
    /// The callback carries the token directly instead of an exchange code.
    #[serde(default)]
    pub token_direct_callback: bool,
    /// How the device-authorization request is encoded.
    ///
    /// RFC 8628 says form-urlencoded, and that is what every platform here uses —
    /// except the ones that answer a bare 400 "platform is empty" because the
    /// parameter went into a JSON body instead of the query string. Recording it
    /// per provider is the difference between a working login and one that reads as
    /// "the platform refuses us".
    #[serde(default)]
    pub body_encoding: LoginBody,
    /// Query parameters the authorization request requires, beyond `client_id`.
    ///
    /// Tencent's WorkBuddy answers `10001:platform is empty` when `platform` is
    /// missing — the error names the missing value, and it is a literal the
    /// manifest knows.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub auth_query: BTreeMap<String, String>,
    /// Headers the authorization request requires.
    ///
    /// WorkBuddy refuses its own endpoint unless the four `X-No-*` headers are
    /// present: they tell the gateway "this request is anonymous, do not look for
    /// a session". Omitting them is the other half of the 400.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub auth_headers: BTreeMap<String, String>,
    /// Fixed body fields the authorization request requires.
    ///
    /// AWS SSO OIDC refuses the device grant without `startUrl`, and the value is a
    /// protocol literal rather than something the operator supplies. Declared
    /// separately from `auth_query` because AWS reads it from the body, not the URL.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub auth_body: BTreeMap<String, String>,
    /// Whether the JSON body uses camelCase OAuth field names.
    ///
    /// AWS SSO OIDC wants `clientId`/`clientSecret`/`deviceCode` in a JSON body,
    /// while the RFC 8628 form platforms want `client_id`/`device_code`. Same
    /// protocol, two spellings; declaring it keeps the field names out of the code.
    #[serde(default)]
    pub camel_case_fields: bool,
    /// Additional hosts the platform may legitimately answer from.
    ///
    /// AWS's device flow lives on `view.awsapps.com` while the platform's own site is
    /// `kiro.dev`. Requiring the two to match sent the operator to a marketing page
    /// with no code in it, so the extra host is declared rather than hard-coded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authorize_hosts: Vec<String>,
    /// A two-step password exchange: fetch a key, then post the encrypted password.
    ///
    /// Declared because the two requests differ in shape and the platform publishes
    /// the key specifically so a client can encrypt without a browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<LoginPassword>,
    /// The callback path a loopback listener should serve.
    ///
    /// Several platforms validate `redirect_uri` down to the **path** before they
    /// render any login UI: Trae refuses `localhost` and any path other than
    /// `/authorize`. Declaring the path here lets the gateway bind
    /// `http://127.0.0.1:<port><path>` and receive the redirect itself.
    ///
    /// This only works when the operator's browser and the gateway are the same
    /// machine. A gateway on a server cannot receive a loopback redirect from
    /// somebody else's browser, so the console must say so rather than offering a
    /// login that silently cannot finish.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loopback_path: Option<String>,
    /// Host to declare in the loopback redirect, when the platform insists on one.
    ///
    /// `127.0.0.1` is the default and the common case — Trae validates it with a
    /// regex. Antigravity's client was registered as a Google *desktop* client and its
    /// reference implementation declares `http://localhost:<port>` verbatim; the two
    /// spellings are not interchangeable to the platform, so a manifest that needs the
    /// other one says so here rather than the code guessing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loopback_host: Option<String>,
    /// Query parameter names the authorize URL carries the callback under.
    ///
    /// `redirect_uri` is the RFC name; Trae uses `auth_callback_url` and validates it
    /// with a regex, so the value must be written **unencoded**. Declaring the names
    /// keeps that platform-specific spelling out of the code.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub redirect_param_names: Vec<String>,
    /// How an authorization code is exchanged, when the platform's shape is not
    /// RFC 6749's form post.
    ///
    /// Accio sends JSON with camelCase field names (`codeVerifier`, `clientId`,
    /// `redirectUri`) to `/api/oauth/token`; posting a form there is answered as a
    /// malformed request, which reads like a rejected login. Declaring the shape keeps
    /// the platform's spelling out of the code, the same way `body_encoding` does for
    /// the device grant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_exchange: Option<LoginCodeExchange>,
    /// An HMAC-SHA1 request signature in the iFlytek account-service format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_signature: Option<AccountSignature>,
    /// Whether the flow is RFC 7636 PKCE: send `code_challenge`, and include
    /// `code_verifier` when polling.
    ///
    /// MiniMax and Qwen both reject a request without it. This build generates and
    /// holds the verifier; the manifest only says the platform wants one.
    #[serde(default)]
    pub pkce: bool,
    /// The `audience` parameter, when the platform requires one (MiniMax).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<String>,
    /// Whether the poll is a GET with every field in the query string.
    ///
    /// WorkBuddy polls with `GET /auth/token?state=…`: a POST answers 404, and the
    /// grant is the whole `state`, not a `device_code` + `grant_type` pair. Declaring
    /// it keeps the poll generic without guessing the platform.
    #[serde(default)]
    pub poll_method: LoginPollMethod,
    /// The query/body key carrying the grant on the poll.
    ///
    /// RFC 8628 calls it `device_code`. WorkBuddy calls it `state` and rejects a
    /// request carrying `device_code`+`grant_type` at all, so the key is declared
    /// rather than assumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_field: Option<String>,
    /// A client-registration step that must run before the device grant.
    ///
    /// AWS SSO OIDC (Kiro's Builder ID login) has no fixed client: the gateway
    /// registers a public client, receives a `clientId`/`clientSecret` pair, and
    /// presents both on `device_authorization` and on every poll. Declaring the step
    /// keeps that in the manifest instead of adding a platform name to the code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub register: Option<LoginRegister>,
    /// A request signature the platform requires on its login endpoints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<LoginSignature>,
    /// The authorization response *is* the credential: no poll, no operator step.
    ///
    /// GLM's guest lane works this way — `POST /user-api/guest/access` answers with
    /// an `access_token` and a `refresh_token` for an anonymous account, so there is
    /// nothing to wait for. Declaring it lets the flow finish synchronously instead
    /// of polling an endpoint that would never answer differently.
    ///
    /// The credential is a **guest** token (`is_guest: true` in the JWT): it works
    /// for the free models and carries no account. That is the platform's own
    /// behaviour, not a gateway shortcut.
    #[serde(default)]
    pub token_from_start: bool,
    /// The device poll issues a device token, but the platform's chat credential
    /// is a job token traded for it: `POST {job_token_endpoint}` with the client
    /// id and `Authorization: Bearer <device token>`. Qoder's qoder.com lane works
    /// this way (`/api/v1/me/jobToken`); storing the device token alone would sign
    /// nothing. Absent means the poll's token is the credential itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_token_endpoint: Option<String>,
    /// The job token's renewal endpoint (`POST` JSON `{refresh_token}`). The old
    /// refresh token is spent by the exchange, so the new pair is saved atomically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_endpoint: Option<String>,
    /// A Personal Access Token exchange: `POST` JSON `{personal_token}` answers a
    /// job token pair without any browser step. Offered as its own login method.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pat_exchange_endpoint: Option<String>,
    /// The device token is itself the chat token: no job-token trade is made
    /// (QwenWork never issues one), and renewal goes to `device_refresh_endpoint`.
    #[serde(default)]
    pub device_only: bool,
    /// A refused job-token trade (4xx) falls back to the device token as the chat
    /// token instead of failing the login. Qoder CN's CLI never makes a job token,
    /// so a 4xx there is a normal branch, not a platform refusal.
    #[serde(default)]
    pub device_chat_fallback: bool,
    /// The device token's renewal endpoint (`POST` JSON `{refresh_token[, target]}`).
    /// Distinct from `refresh_endpoint`, which renews a job token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_refresh_endpoint: Option<String>,
    /// Extra JSON fields on the device renewal body. QwenWork sends `target: "c"`;
    /// without it the endpoint answers a malformed request.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub device_refresh_extra: BTreeMap<String, String>,
    /// Identity is read from this path on the openapi host instead of
    /// `api/v1/userinfo` (QwenWork: the account-context adapter path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userinfo_path: Option<String>,
    /// The identity reply nests the user object under these keys, tried in order
    /// (QwenWork: `data.user`, then `user`). Empty means the reply is the user.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub userinfo_unwrap: Vec<String>,
    /// The enterprise host rule this method's prompt answer is resolved with:
    /// `vpc` (instance under `host_rule_domain`), `dedicated` (any https domain,
    /// `-openapi`/`-gateway` first-label hosts) or `same_host` (web=openapi=api on
    /// the entered domain). Absent means the method takes no host input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_rule: Option<String>,
    /// The VPC suffix domain for `host_rule = "vpc"` (e.g. `vpc.qoder.com.cn`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_rule_domain: Option<String>,
    /// The client id used on a resolved enterprise host, when it differs from the
    /// public site's (Qoder CN dedicated domains use the IDE's production id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_rule_client_id: Option<String>,
    /// Fixed headers the site's own client puts on every openapi call (the poll,
    /// the identity read, the renewal). QwenWork refuses a call that names no
    /// client: its desktop sends `User-Agent: qoderwork/<ver>` and the
    /// `X-QwenWork-*` group. Values are protocol constants, never credentials.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub client_headers: BTreeMap<String, String>,
}

/// One input the operator answers before a login starts — magpie's
/// `auth.methods[].prompts`. The answer travels as `inputs[key]` on the start
/// request and is consumed once (a host name is not a credential, but a PAT is,
/// so `secret` prompts are never logged or stored).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginPrompt {
    pub key: String,
    /// `text` or `password`; anything else is a manifest error.
    pub kind: String,
    pub label: Localized,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

/// How an authorization code is exchanged at the token endpoint.
///
/// The RFC 6749 shape — a form post with `grant_type`/`code`/`redirect_uri`/
/// `client_id`/`code_verifier` — is what this build sends when a manifest says nothing.
/// A platform that spells those fields differently declares them here.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginCodeExchange {
    /// Encoding of the exchange request body.
    #[serde(default)]
    pub body_encoding: LoginBody,
    /// Field name carrying the authorization code. Defaults to `code`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_field: Option<String>,
    /// Field name carrying the PKCE verifier. Defaults to `code_verifier`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verifier_field: Option<String>,
    /// Field name carrying the redirect URI. Defaults to `redirect_uri`.
    ///
    /// Only sent when the platform takes it: the values must match what the authorize
    /// URL declared, verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_field: Option<String>,
    /// Field name carrying the client id. Defaults to `client_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id_field: Option<String>,
    /// Whether `grant_type=authorization_code` is sent at all.
    ///
    /// Accio's exchange takes exactly four fields and has no `grant_type`; sending an
    /// extra key is a parameter it does not recognise.
    #[serde(default)]
    pub send_grant_type: bool,
    /// Whether the platform's JSON spells its field names in camelCase.
    ///
    /// The same fact `camel_case_fields` records for a device grant, repeated here
    /// because a manifest can have one and not the other.
    #[serde(default)]
    pub camel_case_fields: bool,
    /// Fixed fields the platform also wants on the exchange.
    ///
    /// Lobster's `/api/auth/exchange` takes four values beyond the code — a client
    /// version, a uuid, and two millisecond timestamps — none of which can be derived
    /// from the callback. Declaring them keeps one platform's protocol out of the code.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
    /// Extra fields whose value is the current time in milliseconds.
    ///
    /// A literal cannot express "now", and a stale timestamp is a rejected exchange.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_timestamp_ms: Vec<String>,
    /// Extra fields whose value is the time the login *started*, in milliseconds.
    ///
    /// Lobster's `firstKeyfrom` is when the portal was entered; its `latestKeyfrom`
    /// is when the exchange happens. Both are the platform's own vocabulary for the
    /// two ends of one login, so the start time is captured once when the flow begins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_started_at_ms: Vec<String>,
}

/// A client registration performed as part of a login.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginRegister {
    /// Endpoint that issues the client pair.
    pub endpoint: String,
    /// JSON body to send. Declared literally because it is a fixed protocol
    /// constant (a client name and the scopes being requested).
    #[serde(default)]
    pub body: BTreeMap<String, String>,
    /// Dotted path of the issued client id in the reply.
    pub client_id_path: String,
    /// Dotted path of the issued client secret, when one is issued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret_path: Option<String>,
}

/// A computed signature the platform wants on login requests.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginSignature {
    /// Header carrying the signature.
    pub header: String,
    /// Header carrying the timestamp.
    pub timestamp_header: String,
    /// Header carrying the nonce.
    pub nonce_header: String,
    /// Headers carrying per-request random identifiers.
    ///
    /// GLM refuses the guest grant with `40001 bad request` unless a device id and a
    /// request id are present. They are fresh random hex per request, not values the
    /// operator supplies, so they are declared here as names rather than strings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub random_hex_headers: Vec<String>,
    /// Shared secret, when the platform uses one (GLM's is a public constant baked
    /// into its web client, not an account credential).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// How the signed string is assembled.
    #[serde(default)]
    pub template: LoginSignatureTemplate,
}

/// Which signing recipe the platform uses.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginSignatureTemplate {
    /// `md5("<timestamp>-<nonce>-<secret>")`, and the timestamp's second-to-last
    /// digit replaced by a checksum of all its digits (GLM).
    #[default]
    Glm,
}

/// A password exchange against a platform that publishes an RSA key.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginPassword {
    /// Endpoint that hands out the RSA public key and a server nonce.
    pub key_endpoint: String,
    /// Dotted path of the base64 DER public key.
    pub key_path: String,
    /// Dotted path of the server nonce that must accompany the encrypted password.
    pub nonce_path: String,
    /// Endpoint that accepts the encrypted password.
    pub login_endpoint: String,
    /// The `param` key the account identifier travels under.
    #[serde(default = "default_loginid_field")]
    pub loginid_field: String,
    /// The `param` key the encrypted password travels under.
    #[serde(default = "default_password_field")]
    pub password_field: String,
    /// Extra fixed fields in the login `param` object (a `type`, an `expire`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub param: BTreeMap<String, String>,
}

fn default_loginid_field() -> String {
    "loginid".to_owned()
}
fn default_password_field() -> String {
    "password".to_owned()
}

/// The iFlytek account-service HMAC-SHA1 signature.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountSignature {
    /// `Authorization` value prefix; the platform uses `account <id>:<sig>`.
    #[serde(default = "default_account_scheme")]
    pub scheme: String,
    /// Client-shipped key id. A public constant baked into the official client, not
    /// an account credential.
    pub key_id: String,
    /// The matching secret.
    pub key_secret: String,
    /// A header the platform wants on every account-service call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_header: Option<String>,
    /// Value for that header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The envelope both requests are wrapped in: a `base` object of client
    /// identifiers, which the signature does not cover.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub base: BTreeMap<String, String>,
    /// Names in `base` that must hold fresh random hex per request.
    ///
    /// iFlytek's envelope carries a `traceid` that has to be 32 hex characters and
    /// different on each call: a missing one is answered with `010003 请求参数错误`,
    /// which names neither the field nor the reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_random_hex: Vec<String>,
}

fn default_account_scheme() -> String {
    "account".to_owned()
}

/// How the token poll is issued.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginPollMethod {
    /// POST with a body (RFC 8628: `device_code` + `grant_type`).
    #[default]
    Post,
    /// GET with the same fields in the query string (WorkBuddy).
    Get,
}

/// How the authorization request body is encoded.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginBody {
    /// No body at all; every parameter goes in the query string.
    Query,
    /// `application/x-www-form-urlencoded` (RFC 8628).
    #[default]
    Form,
    /// A JSON object.
    Json,
}

/// One way to obtain a credential for a platform.
///
/// The legacy manifest has a single `login` kind. This list makes the *method*
/// an explicit, stable identity: two authorization paths for the same platform
/// (say, a device flow and an imported session) must not be distinguished by
/// their labels or by guessing from the provider id. `id` is what the console
/// sends back when it starts a login; `kind` selects the host's implementation.
///
/// `params` overrides the provider-level `login_params` for this method. Leaving
/// it empty shares them, which is what every single-method provider does.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginMethod {
    pub id: String,
    pub kind: LoginKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Localized>,
    /// Inputs collected before the flow starts (an enterprise host name, a PAT).
    /// The console renders one field per prompt; the answers ride on the start
    /// request as `inputs`, exactly as magpie hands them to `authorize(inputs)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompts: Vec<LoginPrompt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<LoginParams>,
    /// Host-computed. A manifest cannot claim a method is runnable; this field is
    /// ignored when parsing and set from what the host can actually start.
    #[serde(default, skip_deserializing)]
    pub available: bool,
}

/// One platform in the catalogue.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub id: String,
    pub name: Localized,
    pub group: ProviderGroup,
    pub login: LoginKind,
    pub base_url: String,
    /// Where the operator signs in. Required for every driven flow; absent is
    /// legitimate for a manual or credential-free source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_url: Option<String>,
    /// The protocol implementation that serves this provider.
    pub plugin_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_params: Option<LoginParams>,
    /// Static model names for the console to offer before the first sync.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// Authorization methods. Empty means the legacy single `login` kind, which
    /// the catalogue normalizes into a one-entry list at load time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<LoginMethod>,
    /// A catalogue endpoint that differs from the shared plugin's default.
    ///
    /// Platforms that share one generic adapter still have their own catalogue
    /// paths: Xiaohuanxiong serves `api/web/llm/v2/model_catalog` while the
    /// generic OpenAI plugin assumes `models`. Declared per provider, because the
    /// plugin is shared and a plugin-level path would be wrong for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_path: Option<String>,
    /// How the ids are nested in that reply, when it is not `data[].id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_shape: Option<gateway_plugin_api::ModelCatalogShape>,
    /// Host serving the signed identity hop, when it differs from `base_url`.
    /// Qoder serves userinfo on `openapi.qoder.sh` / `openapi.qoder.com.cn` while
    /// chat and the catalogue live on the gateway host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_identity_host: Option<String>,
    /// This platform has nothing to sync, and the reason is a platform fact.
    ///
    /// Deliberately narrow: it means "there is no catalogue to enumerate", not
    /// "this implementation has not learned the endpoint yet". A platform whose
    /// catalogue lives at an unusual path gets `models_path`/`models_shape`
    /// instead. The distinction matters because the flag hides the sync control,
    /// and hiding it on a platform that does have a catalogue is how a missing
    /// implementation passes for a platform limitation — which is exactly what
    /// happened to WorkBuddy, Qoder and Xiaohuanxiong in this repo.
    #[serde(default)]
    pub static_models: bool,
    /// Free-form operator note, surfaced verbatim in the console.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Localized>,
}

/// Display text with an optional Chinese translation, matching the plugin
/// contract so a manifest author learns one shape.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Localized {
    pub default: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub translations: BTreeMap<String, String>,
}

impl Localized {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            default: text.into(),
            translations: BTreeMap::new(),
        }
    }
}

/// Why a provider manifest was not accepted.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SkippedProvider {
    /// File name only: an absolute host path must not reach the API.
    pub manifest: String,
    /// A stable code, never the file's contents.
    pub code: &'static str,
}

/// Everything the console needs about the catalogue, and nothing it does not.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct ProviderList {
    pub providers: Vec<Provider>,
    pub skipped: Vec<SkippedProvider>,
}

/// Per-group counts, so the console can render headings without counting in the
/// browser and a mismatch is visible in one place.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct GroupCount {
    pub group: &'static str,
    pub count: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("provider directory could not be read")]
    Io { kind: std::io::ErrorKind },
    #[error("provider manifest is not valid TOML")]
    InvalidToml,
    #[error("provider manifest failed validation: {0}")]
    Invalid(&'static str),
}

impl Provider {
    /// Fill the method list from the legacy single `login` field.
    ///
    /// Runs once when a catalogue is loaded, so the API and the console always
    /// see a method with a stable id even for a manifest written before methods
    /// existed. `available` is host policy: `manual`/`none` always work, a driven
    /// kind needs parameters to start, and `one_click` has no implementation in
    /// this build, so it must not be offered as runnable.
    pub fn normalize_login_methods(&mut self) {
        if self.methods.is_empty() {
            self.methods.push(LoginMethod {
                prompts: Vec::new(),
                id: self.login.as_str().to_owned(),
                kind: self.login,
                label: None,
                params: None,
                available: false,
            });
        }
        for method in &mut self.methods {
            let params = method.params.clone().or_else(|| self.login_params.clone());
            method.available = method_available(method.kind, params.as_ref());
            method.params = params;
        }
    }

    /// Methods as the host would run them, even for a provider that was built
    /// without going through the catalogue loader (tests, older callers).
    pub fn login_methods(&self) -> Vec<LoginMethod> {
        if self.methods.is_empty() {
            let params = self.login_params.clone();
            vec![LoginMethod {
                prompts: Vec::new(),
                id: self.login.as_str().to_owned(),
                kind: self.login,
                label: None,
                params: params.clone(),
                available: method_available(self.login, params.as_ref()),
            }]
        } else {
            self.methods.clone()
        }
    }

    /// Resolve a method id; `None` selects the primary (first) method, which is
    /// the legacy behavior for callers that only know the provider id.
    pub fn login_method(&self, id: Option<&str>) -> Option<LoginMethod> {
        let methods = self.login_methods();
        match id {
            Some(id) => methods.into_iter().find(|method| method.id == id),
            None => methods.into_iter().next(),
        }
    }

    fn validate(&self) -> Result<(), ProviderError> {
        if !is_identifier(&self.id) {
            return Err(ProviderError::Invalid("invalid provider id"));
        }
        if self.name.default.trim().is_empty() || self.name.default.len() > 200 {
            return Err(ProviderError::Invalid("invalid provider name"));
        }
        // A destination is what this row exists to provide, so an unusable one is
        // a load failure rather than something to discover at first request.
        if !is_http_url(&self.base_url) {
            return Err(ProviderError::Invalid("base_url must be an http(s) URL"));
        }
        if let Some(url) = &self.login_url {
            if !is_http_url(url) {
                return Err(ProviderError::Invalid("login_url must be an http(s) URL"));
            }
        }
        if self.models.len() > 500 {
            return Err(ProviderError::Invalid("too many static models"));
        }
        if self
            .models
            .iter()
            .any(|m| m.trim().is_empty() || m.len() > 256)
        {
            return Err(ProviderError::Invalid("invalid model name"));
        }
        // A driven flow without parameters cannot be started, and a flow that
        // declares parameters but is not driven is a contradiction: one of the two
        // fields is wrong, and guessing which would hide the mistake.
        match (self.login, self.login_params.as_ref()) {
            // `qr` used to be listed here as "takes no parameters", which made the
            // variant unusable: the arm below also required parameters for `qr`, so no
            // manifest could satisfy both. A QR flow is *started* by asking the platform
            // for a code and *finished* by polling it, so it needs both endpoints — the
            // same shape as a device flow, with the operator scanning instead of typing.
            (LoginKind::OneClick, Some(_)) => {
                return Err(ProviderError::Invalid(
                    "one_click does not take login parameters",
                ))
            }
            (LoginKind::None, Some(_)) => {
                return Err(ProviderError::Invalid(
                    "an anonymous source must not declare login parameters",
                ))
            }
            (LoginKind::OAuth | LoginKind::Device | LoginKind::Qr, None) => {
                return Err(ProviderError::Invalid(
                    "a driven login flow requires login_params",
                ))
            }
            (LoginKind::OAuth | LoginKind::Device | LoginKind::Qr, Some(params)) => {
                // A direct-callback flow never exchanges anything: Trae hands the
                // credential itself to the redirect, so demanding a token endpoint
                // would refuse every honest manifest for that shape.
                if !params.token_direct_callback {
                    if params
                        .token_endpoint
                        .as_deref()
                        .is_none_or(|e| e.trim().is_empty())
                    {
                        return Err(ProviderError::Invalid(
                            "login_params.token_endpoint is required",
                        ));
                    }
                    if params
                        .token_endpoint
                        .as_deref()
                        .is_some_and(|e| !is_http_url(e))
                    {
                        return Err(ProviderError::Invalid(
                            "login_params.token_endpoint must be an http(s) URL",
                        ));
                    }
                } else if params
                    .token_endpoint
                    .as_deref()
                    .is_some_and(|e| !is_http_url(e))
                {
                    // Optional, but if declared it must still be a real URL: a manifest
                    // that names one is saying "an exchange exists", and a typo there
                    // would fail only after the operator had already signed in.
                    return Err(ProviderError::Invalid(
                        "login_params.token_endpoint must be an http(s) URL",
                    ));
                }
                if self.login == LoginKind::OAuth {
                    // A code flow needs somewhere to send the operator and
                    // somewhere to exchange the code. Without both, the button
                    // would open a page that cannot start anything.
                    if params
                        .authorize_endpoint
                        .as_deref()
                        .is_none_or(|e| e.trim().is_empty())
                    {
                        return Err(ProviderError::Invalid(
                            "an oauth source requires login_params.authorize_endpoint",
                        ));
                    }
                    if params
                        .authorize_endpoint
                        .as_deref()
                        .is_some_and(|e| !is_http_url(e))
                    {
                        return Err(ProviderError::Invalid(
                            "login_params.authorize_endpoint must be an http(s) URL",
                        ));
                    }
                }
            }
            _ => {}
        }
        // A credential-free lane must not offer a way to sign in, or the console would
        // show a login link for a source that needs nothing.
        //
        // The check used to be `group != Free`, which conflated "no credential" with
        // "free pool": a client-reverse-proxy platform can be anonymous too. Metaso is
        // exactly that — its search endpoint answers without an account, and a
        // logged-in uid/sid only raises a quota. Pinning the rule to a shelf made the
        // honest classification impossible, so it now looks at what the entry actually
        // declares: a login flow, or a page to sign in at.
        if self.login == LoginKind::None {
            if self.login_params.is_some() {
                return Err(ProviderError::Invalid(
                    "a credential-free source must not declare login parameters",
                ));
            }
            if self.login_url.is_some() {
                return Err(ProviderError::Invalid(
                    "a credential-free source must not offer a sign-in page",
                ));
            }
        }
        // Method ids are the console's stable handle. Duplicates or names that
        // are not identifiers would make "start method X" ambiguous or impossible
        // to send as a JSON value without escaping.
        if self.methods.len() > 8 {
            return Err(ProviderError::Invalid("too many login methods"));
        }
        let mut seen = std::collections::HashSet::new();
        for method in &self.methods {
            if !is_identifier(&method.id) {
                return Err(ProviderError::Invalid("invalid login method id"));
            }
            if !seen.insert(method.id.as_str()) {
                return Err(ProviderError::Invalid("duplicate login method id"));
            }
            let params = method.params.as_ref().or(self.login_params.as_ref());
            match method.kind {
                LoginKind::None if params.is_some() => {
                    return Err(ProviderError::Invalid(
                        "a credential-free method must not declare parameters",
                    ))
                }
                LoginKind::OneClick if params.is_some() => {
                    return Err(ProviderError::Invalid(
                        "one_click does not take login parameters",
                    ))
                }
                LoginKind::OAuth | LoginKind::Device | LoginKind::Qr | LoginKind::Password
                    if params.is_none() =>
                {
                    return Err(ProviderError::Invalid(
                        "a driven login method requires parameters",
                    ))
                }
                _ => {}
            }
            // Prompts are the operator's inputs, so their shape is validated here
            // rather than discovered when a login is half started.
            if method.prompts.len() > 4 {
                return Err(ProviderError::Invalid("too many login prompts"));
            }
            let mut prompt_keys = std::collections::HashSet::new();
            for prompt in &method.prompts {
                if !is_identifier(&prompt.key) || !prompt_keys.insert(prompt.key.as_str()) {
                    return Err(ProviderError::Invalid(
                        "invalid or duplicate login prompt key",
                    ));
                }
                if !matches!(prompt.kind.as_str(), "text" | "password") {
                    return Err(ProviderError::Invalid(
                        "login prompt kind must be text or password",
                    ));
                }
            }
            if let Some(params) = params {
                if let Some(rule) = params.host_rule.as_deref() {
                    if !matches!(rule, "vpc" | "dedicated" | "same_host") {
                        return Err(ProviderError::Invalid("unknown host_rule"));
                    }
                    if rule == "vpc" && params.host_rule_domain.is_none() {
                        return Err(ProviderError::Invalid(
                            "vpc host_rule requires host_rule_domain",
                        ));
                    }
                    if method.prompts.is_empty() {
                        return Err(ProviderError::Invalid(
                            "a host_rule method must prompt for the host",
                        ));
                    }
                }
            }
        }
        if self
            .methods
            .iter()
            .any(|method| method.kind == LoginKind::None)
            && self.methods.len() > 1
        {
            return Err(ProviderError::Invalid(
                "a credential-free method cannot be combined with other methods",
            ));
        }
        if let Some(first) = self.methods.first() {
            if first.kind != self.login {
                return Err(ProviderError::Invalid(
                    "login must mirror the first method's kind",
                ));
            }
        }
        Ok(())
    }
}

/// Whether this build can actually run a method of that kind.
///
/// Conservative on purpose: a method that cannot be started must not be rendered
/// as a working button. `one_click` is in the enum for a future reader but no
/// flow implements it, so it stays unavailable rather than failing on click.
fn method_available(kind: LoginKind, params: Option<&LoginParams>) -> bool {
    match kind {
        LoginKind::None | LoginKind::Manual => true,
        LoginKind::OneClick => false,
        LoginKind::OAuth | LoginKind::Device | LoginKind::Qr | LoginKind::Password => {
            params.is_some()
        }
    }
}

fn is_http_url(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed != value || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.contains('@')
}

fn is_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        && !matches!(value.as_bytes().last(), Some(b'-' | b'_'))
}

/// The catalogue plus what could not be loaded.
#[derive(Clone, Debug, Default)]
pub struct ProviderCatalog {
    providers: Vec<Provider>,
    skipped: Vec<SkippedProvider>,
}

impl ProviderCatalog {
    pub fn providers(&self) -> &[Provider] {
        &self.providers
    }

    pub fn skipped(&self) -> &[SkippedProvider] {
        &self.skipped
    }

    pub fn list(&self) -> ProviderList {
        ProviderList {
            providers: self.providers.clone(),
            skipped: self.skipped.clone(),
        }
    }

    /// Count per group in display order, including empty groups so the console
    /// does not silently drop a lane.
    pub fn group_counts(&self) -> Vec<GroupCount> {
        ProviderGroup::ALL
            .into_iter()
            .map(|group| GroupCount {
                group: group.as_str(),
                count: self
                    .providers
                    .iter()
                    .filter(|provider| provider.group == group)
                    .count(),
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|provider| provider.id == id)
    }

    fn insert(&mut self, mut provider: Provider) {
        // Normalize before the row becomes visible, so the API and every consumer
        // see at least one method even for a manifest written before methods
        // existed. Idempotent: a list that is already populated keeps its ids.
        provider.normalize_login_methods();
        // A duplicate id is a configuration error the operator must see: two rows
        // claiming the same platform would make routing ambiguous.
        if self.providers.iter().any(|known| known.id == provider.id) {
            self.skipped.push(SkippedProvider {
                manifest: format!("{}.toml", provider.id),
                code: "provider_duplicate_id",
            });
            return;
        }
        self.providers.push(provider);
        self.providers.sort_by(|a, b| a.id.cmp(&b.id));
    }
}

/// Load every `provider.toml` under `path`.
///
/// Lenient by design, matching the plugin loader: one bad file is recorded and
/// does not stop the rest. An unreadable root is an error, because a configured
/// directory that vanished must not look like "no providers".
pub fn load_provider_dir(path: impl AsRef<Path>) -> Result<ProviderCatalog, ProviderError> {
    let root = path.as_ref();
    std::fs::read_dir(root).map_err(|error| ProviderError::Io { kind: error.kind() })?;
    let mut catalog = ProviderCatalog::default();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(kind) if kind.is_file() && entry.file_name() == "provider.toml" => {
                    load_one(&path, &mut catalog);
                }
                _ => {}
            }
        }
    }
    Ok(catalog)
}

fn file_name(path: &Path) -> String {
    path.parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "provider.toml".into())
}

fn load_one(path: &Path, catalog: &mut ProviderCatalog) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => {
            catalog.skipped.push(SkippedProvider {
                manifest: file_name(path),
                code: "provider_io_failed",
            });
            return;
        }
    };
    // Same size bound as a plugin manifest: a provider file is a directory entry,
    // not a payload.
    if text.len() > 256 * 1024 {
        catalog.skipped.push(SkippedProvider {
            manifest: file_name(path),
            code: "provider_too_large",
        });
        return;
    }
    let provider: Provider = match toml::from_str(&text) {
        Ok(provider) => provider,
        Err(_) => {
            catalog.skipped.push(SkippedProvider {
                manifest: file_name(path),
                code: "provider_invalid_toml",
            });
            return;
        }
    };
    if let Err(error) = provider.validate() {
        let code = match error {
            ProviderError::Invalid(_) => "provider_invalid_descriptor",
            ProviderError::Io { .. } => "provider_io_failed",
            ProviderError::InvalidToml => "provider_invalid_toml",
        };
        catalog.skipped.push(SkippedProvider {
            manifest: file_name(path),
            code,
        });
        return;
    }
    catalog.insert(provider);
}

/// A path a caller can hand to [`load_provider_dir`], kept separate so tests do
/// not have to build one by hand.
pub fn default_catalog_dir(project_root: impl AsRef<Path>) -> PathBuf {
    project_root.as_ref().join("examples").join("providers")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(id: &str) -> Provider {
        Provider {
            id: id.into(),
            name: Localized::new("Platform"),
            group: ProviderGroup::Official,
            login: LoginKind::Manual,
            base_url: "https://api.example/v1".into(),
            login_url: Some("https://example/login".into()),
            plugin_id: "openai-compatible".into(),
            login_params: None,
            models: Vec::new(),
            methods: Vec::new(),
            models_path: None,
            models_shape: None,
            models_identity_host: None,
            static_models: false,
            note: None,
        }
    }

    #[test]
    fn a_legacy_login_normalizes_to_one_stable_method() {
        let mut legacy = provider("legacy");
        legacy.normalize_login_methods();
        let methods = legacy.login_methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].id, "manual");
        assert_eq!(methods[0].kind, LoginKind::Manual);
        assert!(methods[0].available, "manual is always runnable");
        assert_eq!(legacy.login_method(None).unwrap().id, "manual");
        assert_eq!(legacy.login_method(Some("manual")).unwrap().id, "manual");
        assert!(legacy.login_method(Some("missing")).is_none());
    }

    #[test]
    fn declared_methods_are_unique_and_must_mirror_the_legacy_login() {
        let params = LoginParams {
            token_endpoint: Some("https://example/token".into()),
            ..Default::default()
        };
        let mut multi = provider("multi");
        multi.login = LoginKind::Device;
        multi.login_params = Some(params.clone());
        multi.methods = vec![
            LoginMethod {
                prompts: Vec::new(),
                id: "device".into(),
                kind: LoginKind::Device,
                label: None,
                params: None,
                available: false,
            },
            LoginMethod {
                prompts: Vec::new(),
                id: "paste".into(),
                kind: LoginKind::Manual,
                label: None,
                params: None,
                available: false,
            },
        ];
        multi.validate().unwrap();
        multi.normalize_login_methods();
        assert_eq!(multi.methods.len(), 2);
        assert!(multi.methods[0].available, "device has parameters");
        assert!(multi.methods[1].available);

        let mut duplicate = multi.clone();
        duplicate.methods[1].id = "device".into();
        assert!(duplicate.validate().is_err(), "duplicate method ids");

        let mut mismatch = multi.clone();
        mismatch.login = LoginKind::Manual;
        assert!(
            mismatch.validate().is_err(),
            "the legacy login must mirror the first method"
        );

        let mut missing_params = provider("missing-params");
        missing_params.methods = vec![LoginMethod {
            prompts: Vec::new(),
            id: "device".into(),
            kind: LoginKind::Device,
            label: None,
            params: None,
            available: false,
        }];
        assert!(
            missing_params.validate().is_err(),
            "a driven method without parameters cannot start"
        );

        let mut anonymous_mix = provider("anon-mix");
        anonymous_mix.login = LoginKind::None;
        anonymous_mix.login_url = None;
        anonymous_mix.methods = vec![
            LoginMethod {
                prompts: Vec::new(),
                id: "none".into(),
                kind: LoginKind::None,
                label: None,
                params: None,
                available: false,
            },
            LoginMethod {
                prompts: Vec::new(),
                id: "paste".into(),
                kind: LoginKind::Manual,
                label: None,
                params: None,
                available: false,
            },
        ];
        assert!(
            anonymous_mix.validate().is_err(),
            "credential-free cannot be mixed with a login"
        );
    }

    #[test]
    fn the_shipped_catalogue_exposes_a_method_for_every_provider() {
        let catalog = load_provider_dir(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/providers"
        ))
        .expect("shipped catalogue loads");
        for provider in catalog.providers() {
            let methods = provider.login_methods();
            assert!(!methods.is_empty(), "{} has no method", provider.id);
            assert_eq!(methods[0].kind, provider.login, "{}", provider.id);
            assert_eq!(methods[0].id, provider.login.as_str(), "{}", provider.id);
            assert!(
                methods[0].available,
                "{} primary is unavailable",
                provider.id
            );
        }
    }

    #[test]
    fn a_manual_provider_needs_no_login_parameters() {
        provider("manual-one").validate().unwrap();
    }

    #[test]
    fn a_driven_flow_without_parameters_is_rejected() {
        let mut oauth = provider("oauth-one");
        oauth.login = LoginKind::OAuth;
        assert!(oauth.validate().is_err());

        let mut device = provider("device-one");
        device.login = LoginKind::Device;
        assert!(device.validate().is_err());
    }

    #[test]
    fn a_driven_flow_with_parameters_is_accepted() {
        let mut device = provider("device-one");
        device.login = LoginKind::Device;
        device.login_params = Some(LoginParams {
            token_endpoint: Some("https://example/token".into()),
            ..Default::default()
        });
        device.validate().unwrap();
    }

    #[test]
    fn parameters_on_a_flow_that_cannot_use_them_is_rejected() {
        let mut one_click = provider("desktop-one");
        one_click.login = LoginKind::OneClick;
        one_click.login_params = Some(LoginParams::default());
        assert!(one_click.validate().is_err());
    }

    #[test]
    fn a_credential_free_entry_offers_no_way_to_sign_in() {
        // The rule used to be "only the free group may be credential-free", which
        // pinned a fact about credentials to a shelf. Metaso is a client-reverse-proxy
        // platform whose search endpoint answers anonymously, so that rule made the
        // honest classification impossible to express.
        //
        // What still must hold: an entry that needs no credential must offer neither a
        // login flow nor a page to sign in at — either one would put a button in front
        // of the operator for a source that needs nothing from them.
        let mut with_page = provider("anon-with-page");
        with_page.login = LoginKind::None;
        assert!(
            with_page.validate().is_err(),
            "a credential-free entry must not offer a sign-in page"
        );

        let mut with_flow = provider("anon-with-flow");
        with_flow.login = LoginKind::None;
        with_flow.login_url = None;
        with_flow.login_params = Some(Default::default());
        assert!(
            with_flow.validate().is_err(),
            "a credential-free entry must not declare a login flow"
        );

        // A bare anonymous entry — any group — is valid.
        for group in [ProviderGroup::Free, ProviderGroup::Client] {
            let mut anon = provider("anon");
            anon.group = group;
            anon.login = LoginKind::None;
            anon.login_url = None;
            anon.validate().unwrap_or_else(|error| {
                panic!("a bare anonymous entry must be valid, got {error:?}")
            });
        }
    }

    #[test]
    fn a_bad_destination_is_a_load_failure() {
        for bad in [
            "",
            "ftp://example/v1",
            "https://user@example/v1",
            " https://example/v1",
            "https://exa mple/v1",
        ] {
            let mut broken = provider("bad-url");
            broken.base_url = bad.into();
            assert!(broken.validate().is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn a_duplicate_id_is_recorded_not_silently_merged() {
        let mut catalog = ProviderCatalog::default();
        catalog.insert(provider("same"));
        catalog.insert(provider("same"));
        assert_eq!(catalog.providers().len(), 1);
        assert_eq!(catalog.skipped().len(), 1);
        assert_eq!(catalog.skipped()[0].code, "provider_duplicate_id");
    }

    #[test]
    fn group_counts_include_empty_lanes() {
        let mut catalog = ProviderCatalog::default();
        catalog.insert(provider("one"));
        let counts = catalog.group_counts();
        // Derived from ALL rather than a literal: the count was hardcoded when the
        // enum had five variants, so adding `Charity` made this fail instead of
        // simply covering the new lane.
        assert_eq!(counts.len(), ProviderGroup::ALL.len());
        assert_eq!(
            counts
                .iter()
                .find(|count| count.group == "official")
                .unwrap()
                .count,
            1
        );
        assert_eq!(
            counts
                .iter()
                .find(|count| count.group == "sub")
                .unwrap()
                .count,
            0
        );
    }
}

#[cfg(test)]
mod catalog_tests {
    use super::*;

    fn shipped() -> ProviderCatalog {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/providers");
        load_provider_dir(root).expect("shipped catalogue loads")
    }

    #[test]
    fn the_shipped_catalogue_loads_without_skips() {
        let catalog = shipped();
        assert!(
            catalog.skipped().is_empty(),
            "unexpected skips: {:?}",
            catalog
                .skipped()
                .iter()
                .map(|s| (&s.manifest, s.code))
                .collect::<Vec<_>>()
        );
        assert!(catalog.providers().len() >= 15);
    }

    #[test]
    fn every_shipped_provider_binds_a_registered_plugin() {
        // A catalogue row pointing at a plugin this build does not ship would list
        // a platform that cannot be added, which is worse than not listing it.
        let catalog = shipped();
        // The shipped adapters live in examples/plugins, not in the built-in set,
        // so the check has to load that directory exactly as the gateway does.
        let plugin_root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/plugins");
        let plugins =
            crate::load_manifest_dir_lenient(plugin_root).expect("plugin catalogue loads");
        for provider in catalog.providers() {
            assert!(
                plugins.get(&provider.plugin_id).is_some(),
                "{} binds unknown plugin {}",
                provider.id,
                provider.plugin_id
            );
        }
    }

    #[test]
    fn the_catalogue_covers_every_login_kind_that_is_implemented() {
        // The representative set exists to exercise the flows, so a kind with no
        // example would mean a code path nothing ever runs.
        let catalog = shipped();
        // `qr` is implemented but has no shipped source: the reference project's
        // `qr_scan` platforms hand the operator a Cookie to paste, so the gateway
        // cannot drive their scan. Asserting a qr source exists would have meant
        // keeping a button that answers LOGIN_FLOW_UNSUPPORTED when clicked — the
        // exact defect this test would otherwise have hidden.
        for kind in [
            LoginKind::Manual,
            LoginKind::OAuth,
            LoginKind::Device,
            LoginKind::None,
        ] {
            assert!(
                catalog.providers().iter().any(|p| p.login == kind),
                "no shipped provider uses login = {}",
                kind.as_str()
            );
        }
        assert!(
            !catalog.providers().iter().any(|p| p.login == LoginKind::Qr),
            "a qr source appeared: confirm its endpoint is real before shipping it"
        );
    }

    #[test]
    fn device_pending_variants_are_all_represented() {
        // Qoder answers 404, MiniMax 400, and the rest 200. If the representative
        // set only had the common case, the two special paths would go untested.
        let catalog = shipped();
        let pendings: Vec<DevicePending> = catalog
            .providers()
            .iter()
            .filter_map(|p| p.login_params.as_ref().map(|params| params.pending))
            .collect();
        assert!(pendings.contains(&DevicePending::Status200));
        assert!(pendings.contains(&DevicePending::Status404));
        assert!(pendings.contains(&DevicePending::Status400Pending));
    }

    #[test]
    fn every_provider_group_is_represented() {
        let catalog = shipped();
        for group in ProviderGroup::ALL {
            // `custom` is the operator's own endpoint, not a catalogue entry.
            if group == ProviderGroup::Custom {
                continue;
            }
            assert!(
                catalog.providers().iter().any(|p| p.group == group),
                "no shipped provider in group {}",
                group.as_str()
            );
        }
    }

    /// Every catalogue login flow must declare a pending policy its poll can judge.
    ///
    /// Written after three separate "the platform refused us" reports that were all
    /// a declared shape not matching the real answer: WorkBuddy waits with
    /// `200 code:11217`, MiniMax with `400 authorization_pending`, Qoder with `404`,
    /// Cline with `400 authorization_pending`. The declaration is what makes one
    /// poller correct for all four.
    #[test]
    fn every_catalogue_login_declares_how_its_poll_waits() {
        let catalog = shipped();
        for provider in catalog.providers() {
            let Some(params) = &provider.login_params else {
                continue;
            };
            // A flow needs somewhere for the *answer* to come from. Three shapes are
            // honest: a token endpoint to poll or exchange at; a direct callback, where
            // the platform hands over the credential with the redirect itself (Trae);
            // or a loopback listener, where the gateway receives that redirect on a
            // local port instead of on its public origin.
            assert!(
                params.token_endpoint.is_some()
                    || params.token_direct_callback
                    || params.loopback_path.is_some(),
                "{} declares login params with nowhere for the result to arrive",
                provider.id
            );
            // A flow with no device-code endpoint builds its authorize URL locally
            // (Qoder), so it must name the page to open. A password flow has neither:
            // it exchanges a credential in one request and never sends the operator
            // anywhere, so it must declare its two hops instead.
            assert!(
                params.device_authorization_endpoint.is_some()
                    || params.authorize_endpoint.is_some()
                    || params.password.is_some(),
                "{} has no device-code endpoint, no authorize endpoint and no password exchange",
                provider.id
            );
            // A loopback flow has no choice about where it sends the operator: the
            // platform only accepts a redirect to a local port, so the page to open is
            // not optional — without it the manifest describes a listener nothing will
            // ever call.
            if params.loopback_path.is_some() {
                assert!(
                    params.authorize_endpoint.is_some(),
                    "{} pins a loopback callback without an authorize endpoint",
                    provider.id
                );
            }
            // A password flow with no key endpoint cannot encrypt, and the platform
            // would receive a plaintext password — which it rejects and which must
            // never be sent.
            if let Some(password) = &params.password {
                assert!(
                    !password.key_endpoint.is_empty() && !password.login_endpoint.is_empty(),
                    "{} declares a password flow without both endpoints",
                    provider.id
                );
            }
            // A GET poll carries its fields in the query string; the poll code builds
            // that URL when `poll_method = "get"` regardless of how the *start*
            // request was encoded. WorkBuddy is exactly that case — start is JSON,
            // poll is GET — so requiring both to match would forbid a real platform.
            if params.poll_method == LoginPollMethod::Get {
                assert!(
                    params.poll_field.is_some(),
                    "{} polls with GET and must name the field carrying the grant",
                    provider.id
                );
            }
        }
    }

    /// A client-protocol adapter is what makes something a client reverse proxy.
    ///
    /// `REQUIREMENTS.md` §1.1 defines the class by *what the gateway reproduces*:
    /// the protocol an upstream serves only to its own client. A source bound to one
    /// of those adapters is therefore a client relay no matter what its id prefix
    /// says — `sub-antigravity`, `sub-devin` and `sub-kiro` were filed under
    /// subscription purely because of the `sub-` prefix, and the operator reported
    /// exactly that ("订阅反代里混了客户端反代的").
    #[test]
    fn a_client_protocol_adapter_is_never_filed_as_a_subscription() {
        const CLIENT_PROTOCOLS: [&str; 3] = ["cloudcode", "devin", "kiro"];
        let catalog = shipped();
        for provider in catalog.providers() {
            if !CLIENT_PROTOCOLS.contains(&provider.plugin_id.as_str()) {
                continue;
            }
            assert_eq!(
                provider.group,
                ProviderGroup::Client,
                "{} is bound to the {} client protocol but filed as {}",
                provider.id,
                provider.plugin_id,
                provider.group.as_str()
            );
        }
    }

    /// An "official key" must come from the company that runs the model.
    ///
    /// The reference project's own notes describe several entries as aggregator
    /// gateways: the key is real, but it is issued by a reseller, so quota, billing
    /// and availability are not the model vendor's. The operator reported these as
    /// "官方 key 里还有不是正规官方的". Vendors that run their own aggregation
    /// (Vercel, Tencent MaaS, PPIO) stay: they operate the endpoint they sell.
    #[test]
    fn a_reseller_is_not_filed_as_an_official_key() {
        const RESELLERS: [&str; 9] = [
            "api-302ai",
            "api-aihubmix",
            "api-aionly",
            "api-burncloud",
            "api-cherryin",
            "api-dmxapi",
            "api-ocoolai",
            "api-ph8",
            "api-tokendance",
        ];
        let catalog = shipped();
        for id in RESELLERS {
            let provider = catalog
                .get(id)
                .unwrap_or_else(|| panic!("{id} is no longer in the catalogue"));
            assert_eq!(
                provider.group,
                ProviderGroup::Charity,
                "{id} resells other vendors' models and must not be an official key"
            );
        }
        // The vendor-run aggregators are the counter-example: they belong where they
        // are, and a future "move every aggregator" sweep must not take them.
        for id in ["api-gateway", "api-tokenhub", "api-ppio"] {
            let provider = catalog
                .get(id)
                .unwrap_or_else(|| panic!("{id} is no longer in the catalogue"));
            assert_eq!(
                provider.group,
                ProviderGroup::Official,
                "{id} is vendor-run"
            );
        }
    }
}
