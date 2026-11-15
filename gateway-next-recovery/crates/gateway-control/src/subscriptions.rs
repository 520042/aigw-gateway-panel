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
    new_id, now_ms, platform_is_refreshable, RefreshOutcome, StoredSubscriptionCredential,
    SubscriptionAccount, SubscriptionCredentialInput, SubscriptionInput, PLATFORM_CLAUDE_CODE,
    PLATFORM_OAUTH2, PLATFORM_STATIC,
};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::Mutex;

/// A refresh is due when the access token expires within this window.
const PROACTIVE_REFRESH_WINDOW_MS: u64 = 60_000;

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

pub async fn delete(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let linked = state
        .store
        .subscription_linked_sources(&id)
        .map_err(ApiError::storage)?;
    if !linked.is_empty() {
        // Enabled sources still draw credentials from this account; unlink them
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
    // A source may be backed by a pool of accounts. Pick in the operator's
    // configured order, skipping accounts that are cooling down for this source.
    let pool = state
        .store
        .source_accounts(source_id)
        .map_err(ApiError::storage)?;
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
    Ok(BoundCredential {
        secret,
        account_id,
        revision: snapshot.revision,
        source_id: source_id.to_owned(),
    })
}

/// Current access token of an account, refreshing first when it is near expiry.
async fn subscription_token(state: &GatewayContext, account_id: &str) -> Result<String, ApiError> {
    let (account, _) = state
        .store
        .subscription_credential(account_id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SUBSCRIPTION_NOT_FOUND"))?;
    let needs_refresh = account.expires_at.is_some_and(|expires_at| {
        expires_at.saturating_sub(now_ms()) <= PROACTIVE_REFRESH_WINDOW_MS
    });
    if needs_refresh && platform_is_refreshable(&account.platform) {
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
    Ok(credential.access_token)
}

/// Resolve the outbound credential for a source: its own stored secret, or the
/// current access token of the linked subscription account (refreshed first
/// when it is about to expire or has already lapsed).
///
/// Prefer [`bound_credential`] on request paths: this variant does not verify
/// that the configuration is unchanged since the routing decision.
pub async fn resolve_credential(
    state: &GatewayContext,
    record: &gateway_domain::SourceRecord,
) -> Result<Option<String>, ApiError> {
    let account_id = state
        .store
        .subscription_for_source(&record.source.id)
        .map_err(ApiError::storage)?;
    match account_id {
        None => sources::secret(state, record),
        Some(account_id) => Ok(Some(subscription_token(state, &account_id).await?)),
    }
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
    if !credential.refreshable() {
        return Ok(RefreshOutcome::NotRefreshable);
    }
    let (endpoint, client_id, refresh_token, client_secret, scope, allow_private) = match (
        &credential.token_endpoint,
        &credential.client_id,
        &credential.refresh_token,
    ) {
        (Some(endpoint), Some(client_id), Some(refresh_token)) => (
            endpoint.clone(),
            client_id.clone(),
            refresh_token.clone(),
            credential.client_secret.clone(),
            credential.scope.clone(),
            credential.allow_private,
        ),
        _ => return Err(ApiError::new(400, "SUBSCRIPTION_NOT_REFRESHABLE")),
    };
    let mut form = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token.as_str()),
        ("client_id", client_id.as_str()),
    ];
    if let Some(secret) = &client_secret {
        form.push(("client_secret", secret.as_str()));
    }
    if let Some(scope) = &scope {
        form.push(("scope", scope.as_str()));
    }
    let response = match state
        .relay
        .token_request_with(
            &endpoint,
            allow_private,
            &form,
            if credential.token_json {
                gateway_relay::TokenEncoding::Json
            } else {
                gateway_relay::TokenEncoding::Form
            },
        )
        .await
    {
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
            state
                .store
                .set_subscription_status(id, "unknown", Some(message))
                .map_err(ApiError::storage)?;
            return Err(ApiError::new(502, message));
        }
    };
    let access_token = response
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty() && token.len() <= 8192)
        .ok_or_else(|| ApiError::new(502, "SUBSCRIPTION_REFRESH_INVALID"))?;
    // Token rotation: prefer the endpoint's new refresh token, keep the old one
    // when the endpoint does not rotate. Both saved in one atomic write.
    let refresh_token = response
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty() && token.len() <= 8192)
        .map(str::to_owned)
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
