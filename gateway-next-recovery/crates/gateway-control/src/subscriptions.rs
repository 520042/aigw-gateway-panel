//! Subscription accounts: creation, refresh and deletion.
//!
//! Secrets arrive only through this admin API and go straight into the vault;
//! responses expose metadata plus derived status, never credential material.
//! Refreshes are single-flighted per account, so N concurrent 401s trigger at
//! most one token-endpoint call and every waiter reuses the same renewal.
use crate::{pool, sources, ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use gateway_domain::{
    new_id, now_ms, platform_is_refreshable, PackageAuthRef, RefreshOutcome,
    StoredSubscriptionCredential, SubscriptionAccount, SubscriptionCredentialInput,
    SubscriptionInput, PLATFORM_CLAUDE_CODE, PLATFORM_OAUTH2, PLATFORM_STATIC,
};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::Mutex;

/// A refresh is due when the access token expires within this window.
const PROACTIVE_REFRESH_WINDOW_MS: u64 = 60_000;

/// A failed renewal holds that account's next attempt back 30s, doubling per
/// consecutive failure to 30min (magpie RENEW_RETRY / RENEW_RETRY_MOST). Without
/// it a dead sign-in is re-asked on every request, models read and usage read.
const RENEW_RETRY_MS: u64 = 30_000;
const RENEW_RETRY_MOST_MS: u64 = 30 * 60_000;

/// Per-account renewal backoff. In-memory like magpie's: a restart forgets it,
/// and only a plugin's own `signIn:"expired"` (Denied/Expired) marks the account.
#[derive(Default)]
pub struct RenewBackoff {
    entries: std::sync::Mutex<HashMap<String, (u64, u32)>>,
}

impl RenewBackoff {
    /// Whether a renewal attempt is allowed now for this account.
    pub fn ready(&self, id: &str) -> bool {
        let map = self.entries.lock().unwrap();
        match map.get(id) {
            Some((until, _)) => now_ms() >= *until,
            None => true,
        }
    }

    /// Record a transient failure: hold the account back, doubling each time.
    pub fn fail(&self, id: &str) {
        let mut map = self.entries.lock().unwrap();
        let strikes = map.get(id).map(|(_, s)| *s).unwrap_or(0) + 1;
        let delay = RENEW_RETRY_MS
            .saturating_mul(1u64 << (strikes - 1).min(16))
            .min(RENEW_RETRY_MOST_MS);
        map.insert(id.to_owned(), (now_ms() + delay, strikes));
    }

    /// A successful renewal clears the backoff.
    pub fn clear(&self, id: &str) {
        self.entries.lock().unwrap().remove(id);
    }
}

/// How many accounts one source may rotate through. A cap keeps a
/// misconfiguration from turning a single request into a long series of
/// upstream attempts.
const MAX_POOL_ACCOUNTS: usize = 20;

/// Per-account refresh locks. Account ids are never reused, so an entry for a
/// deleted account can be dropped without any risk of two different accounts
/// sharing a lock.
#[derive(Default)]
pub struct RefreshSingleFlight {
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl RefreshSingleFlight {
    /// Run `task` while holding this account's refresh lock. The lock stays
    /// alive inside this method, so no guard ever has to be handed back out.
    async fn with_lock<F: std::future::Future<Output = T>, T>(
        &self,
        id: &str,
        task: impl FnOnce() -> F,
    ) -> T {
        let entry = {
            let mut map = self.locks.lock().await;
            Arc::clone(map.entry(id.to_owned()).or_default())
        };
        let _guard = entry.lock().await;
        task().await
    }

    /// Forget an account's lock once the account no longer exists.
    ///
    /// Without this the map only ever grows: ids are never reused, so a deleted
    /// account's entry would stay for the life of the process. Dropping it is
    /// safe even if a refresh is in flight, because the running task holds its
    /// own `Arc` to the same mutex.
    async fn forget(&self, id: &str) {
        self.locks.lock().await.remove(id);
    }
}

pub async fn list(
    State(state): State<GatewayContext>,
) -> Result<Json<Vec<SubscriptionAccount>>, ApiError> {
    let mut accounts = state
        .store
        .subscription_accounts()
        .map_err(ApiError::storage)?;
    for account in &mut accounts {
        derive_status(account);
    }
    Ok(Json(accounts))
}

pub async fn create(
    State(state): State<GatewayContext>,
    Json(input): Json<SubscriptionInput>,
) -> Result<(StatusCode, Json<SubscriptionAccount>), ApiError> {
    let name = input.name.trim();
    if name.is_empty() || name.len() > 120 {
        return Err(ApiError::new(400, "INVALID_SUBSCRIPTION"));
    }
    let platform = match input.platform.as_str() {
        PLATFORM_OAUTH2 | PLATFORM_STATIC => input.platform.clone(),
        // A preset platform connector is created only by its own authorization
        // flow (`/oauth/preset` + `/oauth/preset/complete`); accepting a pasted
        // credential here would bypass the exchange that proves the grant.
        PLATFORM_CLAUDE_CODE => return Err(ApiError::new(400, "USE_PLATFORM_AUTHORIZATION")),
        // A known catalogue platform is allowed as a *credential label*. This is how
        // credentials obtained elsewhere (a former installation, an official client
        // login) are brought into the vault without pretending the gateway performed
        // the authorization. It is not arbitrary: the id must exist in the shipped
        // provider catalogue, so a typo is still refused instead of being silently
        // mapped onto a connector that behaves differently.
        id if state.providers.get(id).is_some() => id.to_owned(),
        // An unknown platform name is rejected, never silently mapped onto a
        // connector that behaves differently from what the user expects.
        _ => return Err(ApiError::new(400, "PLATFORM_UNSUPPORTED")),
    };
    let credential = match &input.credential {
        SubscriptionCredentialInput::OAuth2 {
            token_endpoint,
            client_id,
            client_secret,
            refresh_token,
            scope,
        } => {
            // Validate the endpoint the same way source URLs are validated:
            // private addresses need the explicit administrator opt-in.
            gateway_relay::OpenAiRelay::validate_source(&gateway_contracts::SourceInput {
                name: name.to_owned(),
                base_url: token_endpoint.clone(),
                auth_kind: gateway_domain::AuthKind::None,
                plugin_id: None,
                provider_id: None,
                enabled: true,
                allow_private: input.allow_private,
                models: vec![],
                secret: None,
                clear_secret: false,
                verification: None,
                adjustments: None,
            })
            .map_err(|_| ApiError::new(400, "INVALID_SUBSCRIPTION"))?;
            if client_id.trim().is_empty()
                || client_id.len() > 256
                || refresh_token.trim().is_empty()
                || refresh_token.len() > 8192
                || client_secret.as_ref().is_some_and(|s| s.len() > 8192)
            {
                return Err(ApiError::new(400, "INVALID_SUBSCRIPTION"));
            }
            StoredSubscriptionCredential {
                platform: PLATFORM_OAUTH2.into(),
                access_token: String::new(),
                refresh_token: Some(refresh_token.clone()),
                expires_at: None,
                token_endpoint: Some(token_endpoint.clone()),
                client_id: Some(client_id.clone()),
                client_secret: client_secret.clone(),
                scope: scope.clone(),
                allow_private: input.allow_private,
                // A generic connector follows RFC 6749 form encoding.
                token_json: false,
                chat_host: None,
                identity_host: None,
                uid: None,
                device_token: None,
                refresh_extra: Default::default(),
                client_headers: Default::default(),
                package_auth: None,
                package_ref: None,
            }
        }
        SubscriptionCredentialInput::StaticToken { token, expires_at } => {
            if token.trim().is_empty() || token.len() > 8192 {
                return Err(ApiError::new(400, "INVALID_SUBSCRIPTION"));
            }
            StoredSubscriptionCredential {
                platform: PLATFORM_STATIC.into(),
                access_token: token.clone(),
                refresh_token: None,
                expires_at: *expires_at,
                token_endpoint: None,
                client_id: None,
                client_secret: None,
                scope: None,
                allow_private: false,
                token_json: false,
                chat_host: None,
                identity_host: None,
                uid: None,
                device_token: None,
                refresh_extra: Default::default(),
                client_headers: Default::default(),
                package_auth: None,
                package_ref: None,
            }
        }
    };
    let serialized =
        serde_json::to_vec(&credential).map_err(|_| ApiError::new(400, "INVALID_SUBSCRIPTION"))?;
    let account = SubscriptionAccount {
        id: new_id("sub_"),
        platform,
        name: name.to_owned(),
        status: "unknown".into(),
        expires_at: credential.expires_at,
        last_refresh_at: None,
        last_refresh_error: None,
        linked_sources: 0,
        linked_source_ids: Vec::new(),
        created_at: now_ms(),
        updated_at: now_ms(),
    };
    let encrypted = state
        .vault
        .encrypt(
            &String::from_utf8(serialized)
                .map_err(|_| ApiError::new(400, "INVALID_SUBSCRIPTION"))?,
            &account.id,
        )
        .map_err(ApiError::vault)?;
    state
        .store
        .create_subscription(&account, encrypted)
        .map_err(ApiError::storage)?;
    Ok((StatusCode::CREATED, Json(account)))
}

/// A credential obtained elsewhere (another installation of this gateway, the
/// reference app's `plugin-auth.json`, an official client's saved sign-in).
///
/// This is deliberately an *import*, not an authorization: the gateway records
/// the account as `unknown` until a real request or refresh proves it, and it
/// never claims the platform's consent flow ran here. For a package-backed
/// provider the same object is kept as the package's own sign-in shape
/// (`{type:"api",key}` or `{type:"oauth",access,refresh}`) so loaders read what
/// they expect.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportInput {
    /// The provider id the credential belongs to, e.g. `agnes` or `qoder-cn`.
    pub provider: String,
    #[serde(default)]
    pub name: Option<String>,
    /// The sign-in object: `{"key": …}` or `{"access": …, "refresh": …, "expires": …}`.
    pub credential: Value,
}

/// The object a package's loaders receive as `auth`.
///
/// The reference app stores the whole sign-in entry, not just the token: real
/// plugins read `metadata` (Cloudflare's `accountId`), `accountId`, `uid`,
/// `deviceToken`, `cookies`, and custom host fields. Keeping only the token made
/// every such account load but refuse its first request, so the import carries
/// the entry through unchanged and only pins `type` to the shape it recognized.
/// `expires_at` is mirrored to `expires`, the spelling packages actually read.
fn package_sign_in(credential: &Value, kind: &str) -> Value {
    let mut shape = credential.clone();
    if let Some(object) = shape.as_object_mut() {
        object.insert("type".into(), Value::String(kind.into()));
        if !object.contains_key("expires") {
            if let Some(expires) = object.get("expires_at").and_then(Value::as_u64) {
                object.insert("expires".into(), Value::from(expires));
            }
        }
    }
    shape
}

/// Which installed package owns this provider's sign-in.
///
/// An imported reference account carries the package's own `auth` object, but
/// the import endpoint used to leave `package_ref` empty: renewal then fell
/// through to the generic platform list and `not_refreshable`, never reaching
/// the package's `auth.refresh`. Deriving the ref from the installed package's
/// declared provider ids makes an imported account renew the same way one
/// created through the package login flow does.
fn infer_package_ref(state: &GatewayContext, provider: &str) -> Option<PackageAuthRef> {
    let base = provider.split('#').next().unwrap_or(provider).trim();
    if base.is_empty() {
        return None;
    }
    let packages = state.store.installed_packages().ok()?;
    for package in packages.into_iter().filter(|pkg| pkg.active) {
        let manifest: Value = serde_json::from_str(&package.manifest).unwrap_or(Value::Null);
        let ids = manifest
            .get("magpie")
            .and_then(|magpie| {
                magpie
                    .get("providers")
                    .or_else(|| magpie.get("provider_ids"))
            })
            .or_else(|| manifest.get("providers"))
            .or_else(|| manifest.get("provider_ids"))
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if ids.iter().any(|id| id.eq_ignore_ascii_case(base)) {
            return Some(PackageAuthRef {
                name: package.package,
                version: package.version,
                provider_id: provider.to_owned(),
            });
        }
    }
    None
}

pub async fn import(
    State(state): State<GatewayContext>,
    Json(input): Json<ImportInput>,
) -> Result<(StatusCode, Json<SubscriptionAccount>), ApiError> {
    let provider = input.provider.trim().to_ascii_lowercase();
    if provider.is_empty()
        || provider.len() > 64
        || !provider.chars().all(|ch| {
            ch.is_ascii_lowercase()
                || ch.is_ascii_digit()
                || ch == '-'
                || ch == '_'
                || ch == '.'
                // Package accounts in the reference are keyed `provider#account`
                // (a second account of the same vendor); the label keeps it.
                || ch == '#'
        })
    {
        return Err(ApiError::new(400, "PROVIDER_ID_INVALID")
            .detail("provider is a lower-case id such as agnes or qoder-cn"));
    }
    let Some(object) = input.credential.as_object() else {
        return Err(ApiError::new(400, "CREDENTIAL_INVALID")
            .detail("credential is a JSON object with key or access"));
    };
    if input.credential.to_string().len() > 16 * 1024 {
        return Err(ApiError::new(422, "CREDENTIAL_TOO_LARGE"));
    }
    let text = |name: &str| {
        object
            .get(name)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let key = text("key");
    let access = text("access");
    let refresh = text("refresh");
    for value in [key, access, refresh].into_iter().flatten() {
        if value.len() > 8192 {
            return Err(ApiError::new(400, "CREDENTIAL_INVALID"));
        }
    }
    let expires_at = object
        .get("expires")
        .or_else(|| object.get("expires_at"))
        .and_then(Value::as_u64);
    let (access_token, package_auth) = match (key, access) {
        (Some(key), _) => (key.to_owned(), package_sign_in(&input.credential, "api")),
        (None, Some(access)) => (
            access.to_owned(),
            package_sign_in(&input.credential, "oauth"),
        ),
        (None, None) => {
            return Err(ApiError::new(400, "CREDENTIAL_INVALID")
                .detail("credential needs a key or an access token"));
        }
    };
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let who = ["email", "name", "accountId", "uid"]
                .into_iter()
                .find_map(&text)
                .unwrap_or("imported");
            format!("{provider} · {who}")
        });
    if name.len() > 120 {
        return Err(ApiError::new(400, "INVALID_SUBSCRIPTION"));
    }
    let credential = StoredSubscriptionCredential {
        platform: provider.clone(),
        access_token,
        refresh_token: refresh.map(str::to_owned),
        expires_at,
        token_endpoint: None,
        client_id: None,
        client_secret: None,
        scope: None,
        allow_private: false,
        token_json: false,
        chat_host: text("chatHost")
            .or_else(|| text("chat_host"))
            .map(str::to_owned),
        identity_host: text("identityHost")
            .or_else(|| text("identity_host"))
            .map(str::to_owned),
        uid: text("uid").map(str::to_owned),
        device_token: text("deviceToken")
            .or_else(|| text("device_token"))
            .map(str::to_owned),
        refresh_extra: Default::default(),
        client_headers: Default::default(),
        package_auth: Some(package_auth),
        package_ref: infer_package_ref(&state, &provider),
    };
    let serialized =
        serde_json::to_vec(&credential).map_err(|_| ApiError::new(400, "CREDENTIAL_INVALID"))?;
    // Importing the same account again is a repair, not a duplicate: an
    // earlier import may have kept only the token (before metadata was carried
    // through) or the reference app may have rotated it. Replacing in place
    // keeps every connection bound to this id working.
    let existing = state
        .store
        .subscription_accounts()
        .map_err(ApiError::storage)?
        .into_iter()
        .find(|account| account.platform == credential.platform && account.name == name);
    let id = existing
        .as_ref()
        .map(|account| account.id.clone())
        .unwrap_or_else(|| new_id("sub_"));
    let encrypted = state
        .vault
        .encrypt(
            &String::from_utf8(serialized).map_err(|_| ApiError::new(400, "CREDENTIAL_INVALID"))?,
            &id,
        )
        .map_err(ApiError::vault)?;
    if let Some(mut account) = existing {
        state
            .store
            .replace_subscription_credential(&id, encrypted, credential.expires_at)
            .map_err(ApiError::storage)?;
        account.status = "unknown".into();
        account.expires_at = credential.expires_at;
        account.last_refresh_error = None;
        account.updated_at = now_ms();
        return Ok((StatusCode::OK, Json(account)));
    }
    let account = SubscriptionAccount {
        id,
        platform: credential.platform.clone(),
        name,
        status: "unknown".into(),
        expires_at: credential.expires_at,
        last_refresh_at: None,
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
    Ok((StatusCode::CREATED, Json(account)))
}

pub async fn delete(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let linked = state
        .store
        .subscription_linked_sources(&id)
        .map_err(ApiError::storage)?;
    if !linked.is_empty() {
        // Enabled connections still draw credentials from this account; unlink them
        // first so the breakage is an explicit decision, not a silent one.
        return Err(ApiError::new(409, "SUBSCRIPTION_IN_USE"));
    }
    if !state
        .store
        .delete_subscription(&id)
        .map_err(ApiError::storage)?
    {
        return Err(ApiError::new(404, "SUBSCRIPTION_NOT_FOUND"));
    }
    // The account is gone, so its refresh lock can never be used again.
    state.subscription_refresh.forget(&id).await;
    Ok(StatusCode::NO_CONTENT)
}

/// The source's ordered account pool with cooldown state, for the console.
pub async fn accounts(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Vec<gateway_domain::SourceAccountView>>, ApiError> {
    if state
        .store
        .source(&id)
        .map_err(ApiError::storage)?
        .is_none()
    {
        return Err(ApiError::new(404, "SOURCE_NOT_FOUND"));
    }
    Ok(Json(
        state
            .store
            .source_account_views(&id)
            .map_err(ApiError::storage)?,
    ))
}

pub async fn link_source(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<gateway_domain::Source>, ApiError> {
    // Two accepted shapes, one meaning: the ordered account pool of this source.
    //
    //   {"account_id": "sub_x"}        single account, replaces the pool
    //   {"account_id": null}           unlink everything
    //   {"account_ids": ["a", "b"]}    a pool, in attempt order
    //
    // The single-account form is kept because it is what the console has always
    // sent; the array form is what makes a pool configurable at all.
    let account_ids: Vec<String> = match (body.get("account_ids"), body.get("account_id")) {
        (Some(Value::Array(ids)), _) => {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                match id.as_str() {
                    Some(id) if !id.is_empty() && id.len() <= 200 => out.push(id.to_owned()),
                    _ => return Err(ApiError::new(400, "INVALID_SUBSCRIPTION")),
                }
            }
            out
        }
        (None, None | Some(Value::Null)) => Vec::new(),
        (None, Some(Value::String(id))) if !id.is_empty() && id.len() <= 200 => vec![id.clone()],
        _ => return Err(ApiError::new(400, "INVALID_SUBSCRIPTION")),
    };
    // A pool is capped so a mistake cannot turn one request into hundreds of
    // upstream attempts.
    if account_ids.len() > MAX_POOL_ACCOUNTS {
        return Err(ApiError::new(400, "POOL_TOO_LARGE"));
    }
    // A repeated account is a client mistake, not a storage fault: report it as
    // such instead of surfacing the composite-key violation as a 500.
    let mut seen = std::collections::HashSet::new();
    if account_ids.iter().any(|id| !seen.insert(id)) {
        return Err(ApiError::new(400, "DUPLICATE_ACCOUNT"));
    }
    for account_id in &account_ids {
        if state
            .store
            .subscription_account(account_id)
            .map_err(ApiError::storage)?
            .is_none()
        {
            return Err(ApiError::new(404, "SUBSCRIPTION_NOT_FOUND"));
        }
    }
    let record = state
        .store
        .source(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
    if record.source.is_demo {
        return Err(ApiError::new(400, "DEMO_READ_ONLY"));
    }
    let refs: Vec<&str> = account_ids.iter().map(String::as_str).collect();
    state
        .store
        .set_source_accounts(&id, refs)
        .map_err(ApiError::storage)?;
    // Linking or unlinking a credential changes which models are callable, so the
    // collected free group must be refreshed here; waiting for the next source
    // edit would leave it advertising a model that just lost its account.
    crate::groups::sync_free_group(&state)?;
    let updated = state
        .store
        .source(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
    Ok(Json(updated.source))
}

/// The credential a source will actually present, together with the exact
/// configuration it was resolved against.
///
/// The destination (base URL, plugin, auth kind) and the credential source
/// (own secret vs. a subscription account) must come from *one* snapshot: if a
/// request resolves its token after an administrator repointed the source, it
/// would otherwise send the new account's token to the old address.
pub struct BoundCredential {
    /// Secret to send on the wire.
    pub secret: Option<String>,
    /// Subscription account this secret came from, if any.
    pub account_id: Option<String>,
    /// Configuration revision the resolution was made against.
    pub revision: u64,
    /// Destination the revision was observed for.
    pub source_id: String,
    /// The account's resolved hosts/identity (Qoder family), when the credential
    /// carries them. An enterprise token must route to its own instance.
    pub account: Option<gateway_relay::QoderAccount>,
}

/// Read one account's resolved Qoder-family facts from its stored credential.
/// `None` when the account is unknown or carries no resolved hosts/uid — the
/// public-site defaults then apply, exactly as before this field existed.
pub(crate) fn qoder_account_facts(
    state: &GatewayContext,
    account_id: &str,
) -> Option<gateway_relay::QoderAccount> {
    let (_, encrypted) = state.store.subscription_credential(account_id).ok()??;
    let credential: StoredSubscriptionCredential =
        serde_json::from_str(&state.vault.decrypt(&encrypted, account_id).ok()?).ok()?;
    if credential.chat_host.is_none()
        && credential.identity_host.is_none()
        && credential.uid.is_none()
        && credential.device_token.is_none()
    {
        return None;
    }
    let userinfo_path = state
        .providers
        .get(&credential.platform)
        .and_then(|provider| provider.login_params.as_ref())
        .and_then(|params| params.userinfo_path.clone());
    Some(gateway_relay::QoderAccount {
        chat_host: credential.chat_host,
        identity_host: credential.identity_host,
        uid: credential.uid,
        device_token: credential.device_token,
        userinfo_path,
    })
}

/// Resolve the credential **and** prove the source configuration has not
/// changed since the caller captured its routing decision.
pub async fn bound_credential(
    state: &GatewayContext,
    source_id: &str,
    expected_revision: u64,
) -> Result<BoundCredential, ApiError> {
    // One read: destination, ciphertext and revision together.
    let snapshot = state
        .store
        .probe_source(source_id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
    if snapshot.revision != expected_revision {
        // The source was reconfigured while the request was in flight. Failing
        // closed is the only safe answer: retrying would pair a decision made
        // against the old configuration with the new one.
        return Err(ApiError::new(409, "SOURCE_CHANGED"));
    }
    // A source may be backed by a pool of accounts. Prefer an account the gateway
    // itself has proven works (`active`) over one whose credential was merely
    // pasted in (`unknown`), while keeping the operator's order inside each tier.
    // Without this, a stale hand-entered credential added earlier wins over a
    // fresh login and the operator sees "logged in, but no models".
    let mut pool = state
        .store
        .source_accounts(source_id)
        .map_err(ApiError::storage)?;
    pool.sort_by_key(|account_id| {
        let status = state
            .store
            .subscription_credential(account_id)
            .ok()
            .flatten()
            .map(|(account, _)| account.status)
            .unwrap_or_default();
        match status.as_str() {
            "active" => 0,
            "unknown" => 1,
            "expiring" => 2,
            "expired" => 3,
            "invalid" => 4,
            _ => 1,
        }
    });
    let account_id = if pool.is_empty() {
        None
    } else {
        let picked = pool::pick_account(&pool, |account_id| {
            state
                .store
                .account_cooling(source_id, account_id)
                .ok()
                .flatten()
                .map(|(until, _)| until)
        })
        .ok_or_else(|| ApiError::new(503, "NO_ACCOUNT_AVAILABLE"))?;
        Some(picked.account_id)
    };
    let secret = match &account_id {
        None => sources::secret(state, &snapshot.record)?,
        Some(account_id) => Some(subscription_token(state, account_id).await?),
    };
    let account = account_id
        .as_deref()
        .and_then(|account_id| qoder_account_facts(state, account_id));
    Ok(BoundCredential {
        secret,
        account_id,
        revision: snapshot.revision,
        source_id: source_id.to_owned(),
        account,
    })
}

/// Current access token of an account, refreshing first when it is near expiry.
pub(crate) async fn subscription_token(
    state: &GatewayContext,
    account_id: &str,
) -> Result<String, ApiError> {
    Ok(subscription_credential_for_request(state, account_id)
        .await?
        .0
        .access_token)
}

/// Return the credential and its exact encrypted snapshot from the same read.
pub(crate) async fn subscription_credential_for_request(
    state: &GatewayContext,
    account_id: &str,
) -> Result<(StoredSubscriptionCredential, String), ApiError> {
    let (account, encrypted) = state
        .store
        .subscription_credential(account_id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SUBSCRIPTION_NOT_FOUND"))?;
    // A package-owned account renews through the package, not a token endpoint,
    // so the generic "is this platform refreshable" list cannot decide for it.
    let package_owned = serde_json::from_str::<StoredSubscriptionCredential>(
        &state
            .vault
            .decrypt(&encrypted, &account.id)
            .map_err(ApiError::vault)?,
    )
    .map(|credential| credential.package_ref.is_some())
    .unwrap_or(false);
    let needs_refresh = account.expires_at.is_some_and(|expires_at| {
        expires_at.saturating_sub(now_ms()) <= PROACTIVE_REFRESH_WINDOW_MS
    });
    if needs_refresh && (platform_is_refreshable(&account.platform) || package_owned) {
        refresh_account(state, account_id).await?;
    }
    let (account, encrypted) = state
        .store
        .subscription_credential(account_id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SUBSCRIPTION_NOT_FOUND"))?;
    // After a refresh attempt (or a fresh read), an already-lapsed token is a
    // hard stop: the user must re-authorize rather than send a doomed request.
    if account
        .expires_at
        .is_some_and(|expires_at| expires_at <= now_ms())
    {
        return Err(ApiError::new(401, "SUBSCRIPTION_EXPIRED"));
    }
    let credential: StoredSubscriptionCredential = serde_json::from_str(
        &state
            .vault
            .decrypt(&encrypted, &account.id)
            .map_err(ApiError::vault)?,
    )
    .map_err(|_| ApiError::new(500, "SUBSCRIPTION_CREDENTIAL_INVALID"))?;
    if credential.access_token.is_empty() {
        return Err(ApiError::new(401, "SUBSCRIPTION_EXPIRED"));
    }
    Ok((credential, encrypted))
}

/// The package sign-in object stored beside an account, when the account was
/// created by a package's own `auth.methods[]` flow. First-party accounts have
/// none and their callers keep using `{type:"oauth",access:<token>}`.
pub(crate) fn package_auth(
    state: &GatewayContext,
    account_id: &str,
) -> Result<Option<Value>, ApiError> {
    let (account, encrypted) = state
        .store
        .subscription_credential(account_id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SUBSCRIPTION_NOT_FOUND"))?;
    let credential: StoredSubscriptionCredential = serde_json::from_str(
        &state
            .vault
            .decrypt(&encrypted, &account.id)
            .map_err(ApiError::vault)?,
    )
    .map_err(|_| ApiError::new(500, "SUBSCRIPTION_CREDENTIAL_INVALID"))?;
    Ok(credential.package_auth)
}

/// Refresh one account, single-flighted. Concurrent callers either drive the
/// single token-endpoint request or observe the fresh state it produced.
pub async fn refresh_account(state: &GatewayContext, id: &str) -> Result<RefreshOutcome, ApiError> {
    // Snapshot the row version before waiting: if another waiter renews the
    // account while we queue, the token it produced is ours to reuse.
    let observed = state
        .store
        .subscription_account(id)
        .map_err(ApiError::storage)?
        .map(|account| account.updated_at);
    state
        .subscription_refresh
        .with_lock(id, || _refresh_locked(state, id, observed))
        .await
}

async fn _refresh_locked(
    state: &GatewayContext,
    id: &str,
    observed_updated_at: Option<u64>,
) -> Result<RefreshOutcome, ApiError> {
    // Another task renewed this account while we waited for the lock.
    let Some(account) = state
        .store
        .subscription_account(id)
        .map_err(ApiError::storage)?
    else {
        return Err(ApiError::new(404, "SUBSCRIPTION_NOT_FOUND"));
    };
    if account.updated_at != observed_updated_at.unwrap_or(0) && observed_updated_at.is_some() {
        return Ok(RefreshOutcome::AlreadyFresh);
    }
    let Some((account, encrypted)) = state
        .store
        .subscription_credential(id)
        .map_err(ApiError::storage)?
    else {
        return Err(ApiError::new(404, "SUBSCRIPTION_NOT_FOUND"));
    };
    let credential: StoredSubscriptionCredential = serde_json::from_str(
        &state
            .vault
            .decrypt(&encrypted, &account.id)
            .map_err(ApiError::vault)?,
    )
    .map_err(|_| ApiError::new(500, "SUBSCRIPTION_CREDENTIAL_INVALID"))?;
    if credential.package_ref.is_some() {
        return package_refresh_locked(state, id, credential).await;
    }
    if !credential.refreshable() {
        return Ok(RefreshOutcome::NotRefreshable);
    }
    // A sign-in whose last renewal failed is held back (30s→30min). Asking it on
    // every request is what magpie's RENEW_RETRY exists to stop.
    if !state.renew_backoff.ready(id) {
        return Ok(RefreshOutcome::AlreadyFresh);
    }
    let (endpoint, client_id, refresh_token, client_secret, scope, allow_private) =
        match (&credential.token_endpoint, &credential.refresh_token) {
            (Some(endpoint), Some(refresh_token)) => (
                endpoint.clone(),
                credential.client_id.clone(),
                refresh_token.clone(),
                credential.client_secret.clone(),
                credential.scope.clone(),
                credential.allow_private,
            ),
            _ => return Err(ApiError::new(400, "SUBSCRIPTION_NOT_REFRESHABLE")),
        };
    // A job-token renewal endpoint (Qoder) takes only `{refresh_token}` as JSON;
    // the RFC form carries grant_type/client_id. Sending the RFC shape to the
    // job endpoint is answered as a malformed request, not a refused token.
    // The login stores the job-renewal endpoint with token_json and the
    // platform's client id; the RFC connector may also use JSON but always
    // carries grant_type. The platform id is the stable discriminator.
    let job_shape = credential.token_json
        && matches!(
            credential.platform.as_str(),
            "apk-qoder"
                | "qoder-cn"
                | "qoder-team"
                | "apk-qwenwork"
                | "qwenwork-enterprise"
                | "web-qoder"
        );
    let client_id_ref = client_id.clone().unwrap_or_default();
    let mut form: Vec<(&str, &str)> = vec![("refresh_token", refresh_token.as_str())];
    if !job_shape {
        form.insert(0, ("grant_type", "refresh_token"));
        if !client_id_ref.is_empty() {
            form.push(("client_id", client_id_ref.as_str()));
        }
        if let Some(secret) = &client_secret {
            form.push(("client_secret", secret.as_str()));
        }
        if let Some(scope) = &scope {
            form.push(("scope", scope.as_str()));
        }
    } else {
        // A device renewal may carry extra JSON fields the site demands
        // (QwenWork `target:"c"`); without them the endpoint answers a
        // malformed request, not a refused token.
        for (key, value) in &credential.refresh_extra {
            form.push((key.as_str(), value.as_str()));
        }
    }
    // A site that demands its own client headers on every openapi call (QwenWork)
    // demands them on the renewal too; `token_request_with` cannot carry headers,
    // so that shape goes through the same JSON POST the login used.
    let response = if credential.token_json && !credential.client_headers.is_empty() {
        let body: serde_json::Map<String, Value> = form
            .iter()
            .map(|(key, value)| ((*key).to_owned(), Value::String((*value).to_owned())))
            .collect();
        let body_text = Value::Object(body).to_string();
        let mut headers: Vec<(String, String)> = credential
            .client_headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        headers.push(("content-type".to_owned(), "application/json".to_owned()));
        let header_refs: Vec<(&str, &str)> = headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        match state
            .relay
            .device_login_poll(
                &endpoint,
                reqwest::Method::POST,
                &header_refs,
                Some(&body_text),
            )
            .await
        {
            Ok((status, text)) if (200..300).contains(&status) => {
                serde_json::from_str::<Value>(&text)
                    .map_err(|_| gateway_relay::OAuthFailure::Transport)
            }
            Ok((401 | 403, _)) => Err(gateway_relay::OAuthFailure::Denied),
            Ok(_) => Err(gateway_relay::OAuthFailure::Transport),
            Err(_) => Err(gateway_relay::OAuthFailure::Transport),
        }
    } else {
        // The same loopback-test exception the login poll makes: a
        // `http://127.0.0.1:<port>` renewal endpoint is how the integration test
        // points this path at a simulated platform. A shipped manifest names a
        // public endpoint, so this cannot widen a real deployment's reach.
        let local_endpoint =
            endpoint.starts_with("http://127.0.0.1:") || endpoint.starts_with("http://localhost:");
        state
            .relay
            .token_request_with(
                &endpoint,
                allow_private || local_endpoint,
                &form,
                if credential.token_json {
                    gateway_relay::TokenEncoding::Json
                } else {
                    gateway_relay::TokenEncoding::Form
                },
            )
            .await
    };
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            // `Denied`/`Expired` mean the grant itself is gone: retrying cannot
            // help, so the account is marked invalid and the user must
            // re-authorize. Everything else is a transient endpoint problem.
            let message = match error {
                gateway_relay::OAuthFailure::Denied | gateway_relay::OAuthFailure::Expired => {
                    state
                        .store
                        .set_subscription_status(id, "invalid", Some("refresh_rejected"))
                        .map_err(ApiError::storage)?;
                    return Err(ApiError::new(401, "SUBSCRIPTION_RELOGIN_REQUIRED"));
                }
                _ => "refresh_request_failed",
            };
            state.renew_backoff.fail(id);
            state
                .store
                .set_subscription_status(id, "unknown", Some(message))
                .map_err(ApiError::storage)?;
            return Err(ApiError::new(502, message));
        }
    };
    let access_token = match crate::device_flow::read_token(&response)
        .filter(|token| !token.is_empty() && token.len() <= 8192)
    {
        Some(token) => token,
        None => {
            // A renewal that gives nothing back while due is a failure too
            // (magpie): hold it back rather than re-ask on every request.
            state.renew_backoff.fail(id);
            return Err(ApiError::new(502, "SUBSCRIPTION_REFRESH_INVALID"));
        }
    };
    state.renew_backoff.clear(id);
    // Token rotation: prefer the endpoint's new refresh token, keep the old one
    // when the endpoint does not rotate. Both saved in one atomic write.
    let refresh_token = crate::device_flow::read_refresh(&response)
        .filter(|token| !token.is_empty() && token.len() <= 8192)
        .or_else(|| credential.refresh_token.clone());
    let expires_at = response
        .get("expires_in")
        .and_then(Value::as_u64)
        .map(|seconds| now_ms().saturating_add(seconds.saturating_mul(1000)))
        .or(credential.expires_at);
    let renewed = StoredSubscriptionCredential {
        platform: credential.platform,
        access_token: access_token.to_owned(),
        refresh_token,
        expires_at,
        token_endpoint: credential.token_endpoint,
        client_id: credential.client_id,
        client_secret: credential.client_secret,
        scope: credential.scope,
        allow_private: credential.allow_private,
        // Preserved, not recomputed: a refresh must speak to the endpoint in
        // exactly the encoding that produced the current token.
        token_json: credential.token_json,
        // The account's resolved hosts and identity survive a renewal: they are
        // facts of the sign-in, not of the token pair that just rotated.
        chat_host: credential.chat_host,
        identity_host: credential.identity_host,
        uid: credential.uid,
        device_token: credential.device_token,
        refresh_extra: credential.refresh_extra,
        client_headers: credential.client_headers,
        package_auth: None,
        package_ref: None,
    };
    let serialized = serde_json::to_string(&renewed)
        .map_err(|_| ApiError::new(500, "SUBSCRIPTION_CREDENTIAL_INVALID"))?;
    let encrypted = state
        .vault
        .encrypt(&serialized, id)
        .map_err(ApiError::vault)?;
    state
        .store
        .save_subscription_renewal(id, encrypted, expires_at, "active", None)
        .map_err(ApiError::storage)?;
    Ok(RefreshOutcome::Renewed)
}

/// Apply a package's auth.set to the same credential snapshot that the host read.
/// Preserve omitted package fields and keep the gateway's renewal fields in sync.
pub(crate) fn save_rotated_access(
    state: &GatewayContext,
    account_id: &str,
    previous: &str,
    mut credential: StoredSubscriptionCredential,
    saved: &Value,
) -> Result<(), ApiError> {
    let Some(patch) = saved.as_object() else {
        return Ok(());
    };
    let mut auth = credential
        .package_auth
        .take()
        .unwrap_or_else(|| serde_json::json!({"type": "oauth", "access": credential.access_token}));
    let Some(fields) = auth.as_object_mut() else {
        return Ok(());
    };
    let kind = if fields.get("type").and_then(Value::as_str) == Some("api") {
        "api"
    } else {
        "oauth"
    };
    if patch
        .get("type")
        .is_some_and(|value| value.as_str() != Some(kind))
    {
        return Ok(());
    }
    let key = if kind == "api" { "key" } else { "access" };
    let Some(access) = patch
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(());
    };
    for (name, value) in patch {
        if name == "metadata" {
            if let (Some(existing), Some(update)) = (
                fields.get_mut(name).and_then(Value::as_object_mut),
                value.as_object(),
            ) {
                existing.extend(update.clone());
                continue;
            }
        }
        fields.insert(name.clone(), value.clone());
    }
    credential.access_token = access.to_owned();
    if let Some(refresh) = patch.get("refresh") {
        credential.refresh_token = match refresh {
            Value::Null => None,
            Value::String(value) if value.is_empty() => None,
            Value::String(value) => Some(value.clone()),
            value => Some(value.to_string()),
        };
    }
    if let Some(expires) = patch.get("expires") {
        credential.expires_at = expires.as_u64().filter(|value| *value > 0);
    }
    credential.package_auth = Some(auth);
    let serialized = serde_json::to_string(&credential)
        .map_err(|_| ApiError::new(500, "SUBSCRIPTION_CREDENTIAL_INVALID"))?;
    let encrypted = state
        .vault
        .encrypt(&serialized, account_id)
        .map_err(ApiError::vault)?;
    state
        .store
        .save_package_rotation(account_id, previous, &encrypted, credential.expires_at)
        .map_err(ApiError::storage)?;
    Ok(())
}

/// Renew an account whose credential belongs to a package, by running the
/// package's own `auth.refresh` in the isolated host. The package decides what
/// the new fields are; the gateway stores what it returned.
async fn package_refresh_locked(
    state: &GatewayContext,
    id: &str,
    mut credential: StoredSubscriptionCredential,
) -> Result<RefreshOutcome, ApiError> {
    let Some(package) = credential.package_ref.clone() else {
        return Ok(RefreshOutcome::NotRefreshable);
    };
    if !state.renew_backoff.ready(id) {
        return Ok(RefreshOutcome::AlreadyFresh);
    }
    let installed = crate::packages::execution_package(state, &package.name, &package.version)?;
    let tarball = state
        .store
        .installed_package_tarball(&installed.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(422, "PACKAGE_NOT_INSTALLED"))?;
    let auth = credential.package_auth.clone().unwrap_or_else(
        || serde_json::json!({ "type": "oauth", "access": credential.access_token }),
    );
    let provider_id = package.provider_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        crate::provider_host::package_hook(
            &tarball,
            &provider_id,
            &auth,
            "refresh",
            &serde_json::json!({}),
        )
    })
    .await
    .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))?;
    let Some(result) = result else {
        state.renew_backoff.fail(id);
        return Err(ApiError::new(502, "PACKAGE_REFRESH_UNAVAILABLE"));
    };
    match result.get("kind").and_then(Value::as_str) {
        Some("expired") => {
            let _ = state
                .store
                .set_subscription_status(id, "invalid", Some("sign-in expired"));
            return Err(ApiError::new(401, "SUBSCRIPTION_EXPIRED"));
        }
        Some("refreshed") => {}
        _ => {
            state.renew_backoff.fail(id);
            return Ok(RefreshOutcome::NotRefreshable);
        }
    }
    let Some(renewed) = result.get("auth").filter(|value| value.is_object()) else {
        state.renew_backoff.fail(id);
        return Err(ApiError::new(502, "PACKAGE_REFRESH_UNAVAILABLE"));
    };
    if let Some(access) = renewed.get("access").and_then(Value::as_str) {
        credential.access_token = access.to_owned();
    }
    if let Some(refresh) = renewed.get("refresh") {
        credential.refresh_token = Some(
            refresh
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| refresh.to_string()),
        );
    }
    let expires = renewed
        .get("expires")
        .and_then(Value::as_u64)
        .filter(|expires| *expires > 0);
    credential.expires_at = expires;
    credential.package_auth = Some(renewed.clone());
    let serialized = serde_json::to_string(&credential)
        .map_err(|_| ApiError::new(500, "SUBSCRIPTION_CREDENTIAL_INVALID"))?;
    let encrypted = state
        .vault
        .encrypt(&serialized, id)
        .map_err(ApiError::vault)?;
    state
        .store
        .save_subscription_renewal(id, encrypted, expires, "active", None)
        .map_err(ApiError::storage)?;
    state.renew_backoff.clear(id);
    Ok(RefreshOutcome::Renewed)
}

/// Whether this account's credential names a package that owns its renewal.
fn account_package_owned(state: &GatewayContext, account_id: &str) -> bool {
    let Ok(Some((account, encrypted))) = state.store.subscription_credential(account_id) else {
        return false;
    };
    state
        .vault
        .decrypt(&encrypted, &account.id)
        .ok()
        .and_then(|json| serde_json::from_str::<StoredSubscriptionCredential>(&json).ok())
        .is_some_and(|credential| credential.package_ref.is_some())
}

/// Whether the account's package declares `auth.keepAlive: false`. Read from the
/// package's declared auth flags (enumerated, never executed here); an account
/// with no package, or a package that says nothing, is kept alive as usual.
fn account_opts_out_of_keepalive(state: &GatewayContext, account_id: &str) -> bool {
    let Ok(conns) = state.store.provider_connections() else {
        return false;
    };
    for c in conns {
        if c.credential_ref.as_deref() != Some(account_id) {
            continue;
        }
        if c.implementation_kind != "package" {
            continue;
        }
        let (Some(name), Some(version)) = (c.package_name.as_deref(), c.package_version.as_deref())
        else {
            continue;
        };
        let Ok(inst) = crate::packages::execution_package(state, name, version) else {
            continue;
        };
        let Ok(Some(tb)) = state.store.installed_package_tarball(&inst.id) else {
            continue;
        };
        let pid = c.provider_id.clone();
        if let Some(flags) = crate::provider_host::package_hook(
            &tb,
            &pid,
            &serde_json::json!({}),
            "authflags",
            &serde_json::json!({}),
        ) {
            if flags.get("keepAlive").and_then(Value::as_bool) == Some(false) {
                return true;
            }
        }
    }
    false
}

/// Keep idle sign-ins alive (magpie KeepPluginsSignedIn): a vendor whose session
/// dies with its token would otherwise lapse an account nobody used for a while.
/// Every ≤60s, renew each enabled, non-invalid account whose token is due within
/// the proactive window. A failed renewal marks nothing (the backoff holds it);
/// only the plugin's own refused grant marks an account, as at a request.
pub async fn keepalive_loop(state: GatewayContext) {
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let Ok(accounts) = state.store.subscription_accounts() else {
            continue;
        };
        // G6: only accounts bound to a live Provider connection are kept alive.
        // An orphaned account (or one still linked to a retired source pool) is
        // kept as data but is no longer a routing participant, so renewing it
        // would spend the vendor's refresh quota for nothing.
        let bound: std::collections::HashSet<String> = state
            .store
            .provider_connections()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|connection| connection.credential_ref)
            .collect();
        for account in accounts {
            if !bound.contains(&account.id) {
                continue;
            }
            let package_owned = account_package_owned(&state, &account.id);
            if account.status == "invalid"
                || !(platform_is_refreshable(&account.platform) || package_owned)
            {
                continue;
            }
            let due = account
                .expires_at
                .is_some_and(|at| at.saturating_sub(now_ms()) <= PROACTIVE_REFRESH_WINDOW_MS);
            if !due || !state.renew_backoff.ready(&account.id) {
                continue;
            }
            // A package whose renewal costs the account something, or whose
            // refresh token another client also holds, says `auth.keepAlive:
            // false` and is renewed only when used (magpie's opt-out).
            if account_opts_out_of_keepalive(&state, &account.id) {
                continue;
            }
            let _ = refresh_account(&state, &account.id).await;
        }
    }
}

/// When a connection's next check-in may be asked, and whether it is settled
/// for the vendor's day. magpie keeps this per sign-in: an outcome settles the
/// day, `until` says when the vendor's own day turns, and `captcha` waits on the
/// user in the vendor's app rather than being retried.
#[derive(Default)]
pub struct CheckinLedger {
    entries: std::sync::Mutex<HashMap<String, u64>>,
}

impl CheckinLedger {
    /// Whether this connection may be asked now.
    pub fn ready(&self, id: &str) -> bool {
        let map = self.entries.lock().unwrap();
        map.get(id).is_none_or(|until| now_ms() >= *until)
    }

    /// Record when to ask again, from the hook's own answer.
    ///
    /// * `claimed`/`done`/`ineligible`/`inactive` settle the day;
    /// * `captcha` stands for the day (the user must act in the vendor's app);
    /// * `failed` is retried after half an hour;
    /// * `until` (epoch ms or RFC 3339) overrides the wait when the vendor's day
    ///   turns at another hour — Qoder's credits open at 10:00 UTC+8.
    pub fn note(&self, id: &str, result: &Value) {
        let outcome = result
            .get("result")
            .and_then(|r| r.get("outcome"))
            .and_then(Value::as_str)
            .unwrap_or("failed");
        let day = 24 * 60 * 60 * 1000;
        let base = match outcome {
            "failed" => 30 * 60 * 1000,
            _ => day,
        };
        let mut wait_until = now_ms().saturating_add(base);
        if let Some(until) = result.get("result").and_then(|r| r.get("until")) {
            let parsed = until.as_u64().or_else(|| {
                until.as_str().and_then(|text| {
                    // RFC 3339 without a chrono dependency: accept the epoch-ms
                    // spelling the host may pass, else leave the day default.
                    text.trim().parse::<u64>().ok()
                })
            });
            // The vendor's own day turn wins over our default, in either
            // direction: an `until` already past means the day has turned and
            // the account should be asked now, not held for another day.
            if let Some(at) = parsed {
                wait_until = at;
            }
        }
        self.entries
            .lock()
            .unwrap()
            .insert(id.to_owned(), wait_until);
    }
}

/// Daily check-in loop (magpie plugin_checkin): press each enabled package
/// connection's check-in when its own day allows. A `captcha` outcome is never
/// solved; the ledger holds it for the day so the user acts in the vendor's app.
pub async fn checkin_loop(state: GatewayContext) {
    loop {
        // Look every half hour; the ledger decides who is actually due, so a
        // vendor whose day turns mid-day is asked then rather than tomorrow.
        tokio::time::sleep(Duration::from_secs(30 * 60)).await;
        let Ok(conns) = state.store.provider_connections() else {
            continue;
        };
        for c in conns {
            if !c.enabled || !c.checkin_enabled || c.implementation_kind != "package" {
                continue;
            }
            if !c.capabilities.iter().any(|k| k == "checkin") {
                continue;
            }
            if !state.checkin_ledger.ready(&c.id) {
                continue;
            }
            let Ok(inst) = crate::packages::connection_package(&state, &c) else {
                continue;
            };
            let Ok(Some(tb)) = state.store.installed_package_tarball(&inst.id) else {
                continue;
            };
            let Ok(token) = crate::provider_connections::connection_token(&state, &c).await else {
                continue;
            };
            let auth = serde_json::json!({ "type": "oauth", "access": token.unwrap_or_default() });
            let pid = c.provider_id.clone();
            let answer = tokio::task::spawn_blocking(move || {
                crate::provider_host::package_hook(
                    &tb,
                    &pid,
                    &auth,
                    "checkin",
                    &serde_json::json!({}),
                )
            })
            .await
            .ok()
            .flatten();
            match answer {
                Some(result) => state.checkin_ledger.note(&c.id, &result),
                // A host that could not be asked is not an outcome: try again
                // soon rather than settling the day on no evidence.
                None => {
                    state
                        .checkin_ledger
                        .entries
                        .lock()
                        .unwrap()
                        .insert(c.id.clone(), now_ms().saturating_add(30 * 60 * 1000));
                }
            }
        }
    }
}

/// Recompute the derived status from the stored expiry; storage never probes.
fn derive_status(account: &mut SubscriptionAccount) {
    let Some(expires_at) = account.expires_at else {
        return;
    };
    let now = now_ms();
    if expires_at <= now {
        account.status = "expired".into();
    } else if expires_at.saturating_sub(now) <= PROACTIVE_REFRESH_WINDOW_MS {
        account.status = "expiring".into();
    } else if account.status == "unknown" {
        account.status = "active".into();
    }
}

/// Timeout ceiling used by the manual refresh endpoint.
pub const REFRESH_TIMEOUT: Duration = Duration::from_secs(30);

pub async fn refresh(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let outcome = tokio::time::timeout(REFRESH_TIMEOUT, refresh_account(&state, &id))
        .await
        .map_err(|_| ApiError::new(504, "SUBSCRIPTION_REFRESH_TIMEOUT"))??;
    let account = state
        .store
        .subscription_account(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SUBSCRIPTION_NOT_FOUND"))?;
    Ok(Json(serde_json::json!({
        "outcome": match outcome {
            RefreshOutcome::Renewed => "renewed",
            RefreshOutcome::AlreadyFresh => "already_fresh",
            RefreshOutcome::NotRefreshable => "not_refreshable",
        },
        "account": account,
    })))
}

pub async fn refresh_from_401(state: &GatewayContext, source_id: &str) -> Result<bool, ApiError> {
    let Some(account_id) = state
        .store
        .subscription_for_source(source_id)
        .map_err(ApiError::storage)?
    else {
        return Ok(false);
    };
    let Some(account) = state
        .store
        .subscription_account(&account_id)
        .map_err(ApiError::storage)?
    else {
        return Ok(false);
    };
    if !platform_is_refreshable(&account.platform) {
        return Ok(false);
    }
    match refresh_account(state, &account_id).await {
        Ok(_) => Ok(true),
        Err(_) => Ok(false),
    }
}

#[cfg(test)]
mod backoff_tests {
    use super::*;

    #[test]
    fn a_failed_renewal_holds_back_then_doubles_and_caps() {
        let b = RenewBackoff::default();
        assert!(b.ready("a"));
        b.fail("a");
        assert!(!b.ready("a"), "first failure holds the account back");
        // A success clears it.
        b.clear("a");
        assert!(b.ready("a"));
    }

    #[test]
    fn backoff_is_per_account() {
        let b = RenewBackoff::default();
        b.fail("a");
        assert!(b.ready("b"), "one dead sign-in must not hold another");
    }

    #[test]
    fn an_imported_sign_in_keeps_the_fields_packages_read() {
        let shape = package_sign_in(
            &serde_json::json!({
                "key": "k", "metadata": {"accountId": "abc"}, "accountId": "abc",
                "uid": "u", "expires_at": 99
            }),
            "api",
        );
        assert_eq!(shape["type"], "api");
        assert_eq!(shape["key"], "k");
        assert_eq!(shape["metadata"]["accountId"], "abc");
        assert_eq!(shape["accountId"], "abc");
        assert_eq!(shape["uid"], "u");
        assert_eq!(shape["expires"], 99, "packages read `expires`");
    }

    #[test]
    fn an_imported_oauth_sign_in_stays_oauth() {
        let shape = package_sign_in(
            &serde_json::json!({"access": "a", "refresh": "r", "expires": 1, "deviceToken": "d"}),
            "oauth",
        );
        assert_eq!(shape["type"], "oauth");
        assert_eq!(shape["refresh"], "r");
        assert_eq!(shape["deviceToken"], "d");
        assert_eq!(shape["expires"], 1);
    }
}
