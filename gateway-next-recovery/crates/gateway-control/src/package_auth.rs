//! Package-owned sign-in (magpie `auth.methods[]`).
//!
//! A community package declares how its platform signs in. The gateway does not
//! re-implement those protocols: the package's own `authorize`/`callback` run in
//! the isolated Node host, and the gateway stores the resulting credential as an
//! account and optionally binds it to the connection selected at sign-in.
use crate::{
    login::{bind_login_account, LoginTarget},
    ApiError, GatewayContext,
};
use axum::{
    extract::{Path, State},
    Json,
};
use gateway_domain::{
    new_id, now_ms, PackageAuthRef, StoredSubscriptionCredential, SubscriptionAccount,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginStartInput {
    pub provider_id: String,
    pub connection_id: Option<String>,
    pub method_index: usize,
    #[serde(default)]
    pub inputs: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiAccountInput {
    pub provider_id: String,
    pub connection_id: Option<String>,
    pub method_index: usize,
    pub key: String,
    #[serde(default)]
    pub inputs: Value,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginCodeInput {
    pub code: String,
}

struct PackageSource {
    package_name: String,
    version: String,
    sha256: String,
    tarball: Vec<u8>,
}

impl PackageSource {
    fn login_target(
        &self,
        state: &GatewayContext,
        id: Option<&str>,
        provider: &str,
    ) -> Result<Option<LoginTarget>, ApiError> {
        LoginTarget::resolve(
            state,
            id,
            provider,
            Some((&self.package_name, &self.version, &self.sha256)),
        )
    }
}

fn load_source(state: &GatewayContext, id: &str) -> Result<PackageSource, ApiError> {
    let package = state
        .store
        .installed_package(id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_FOUND"))?;
    if !package.active {
        return Err(ApiError::new(409, "PACKAGE_NOT_ENABLED"));
    }
    let tarball = state
        .store
        .installed_package_tarball(&package.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_FOUND"))?;
    Ok(PackageSource {
        package_name: package.package,
        version: package.version,
        sha256: package.sha256,
        tarball,
    })
}

/// The live provider name + the declared method at `index`, read from the same
/// runtime enumeration the console shows. Refusing an index the package does not
/// declare keeps the console and the host on one list.
async fn method_meta(
    source: &PackageSource,
    provider_id: &str,
    method_index: usize,
) -> Result<(String, Value), ApiError> {
    let tarball = source.tarball.clone();
    let providers =
        tokio::task::spawn_blocking(move || crate::provider_host::enumerate_methods(&tarball))
            .await
            .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))?
            .ok_or_else(|| ApiError::new(503, "PROVIDER_HOST_UNAVAILABLE"))?;
    let provider = providers
        .as_array()
        .and_then(|all| {
            all.iter()
                .find(|entry| entry.get("id").and_then(Value::as_str) == Some(provider_id))
        })
        .ok_or_else(|| ApiError::new(422, "PACKAGE_PROVIDER_UNKNOWN"))?;
    let method = provider
        .get("methods")
        .and_then(Value::as_array)
        .and_then(|methods| methods.get(method_index))
        .cloned()
        .ok_or_else(|| ApiError::new(422, "PACKAGE_LOGIN_METHOD_UNKNOWN"))?;
    let name = provider
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(provider_id)
        .to_owned();
    Ok((name, method))
}

/// Start an OAuth/device sign-in owned by the package.
pub async fn start(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<LoginStartInput>,
) -> Result<Json<Value>, ApiError> {
    if input.provider_id.trim().is_empty() {
        return Err(ApiError::new(400, "PROVIDER_ID_REQUIRED"));
    }
    let source = load_source(&state, &id)?;
    let target = source.login_target(
        &state,
        input.connection_id.as_deref(),
        input.provider_id.trim(),
    )?;
    let (_, method) = method_meta(&source, input.provider_id.trim(), input.method_index).await?;
    if method.get("type").and_then(Value::as_str) != Some("oauth") {
        return Err(ApiError::new(400, "PACKAGE_LOGIN_NOT_OAUTH"));
    }
    let provider_id = input.provider_id.trim().to_owned();
    let inputs = if input.inputs.is_null() {
        json!({})
    } else if input.inputs.is_object() {
        input.inputs
    } else {
        return Err(ApiError::new(400, "PACKAGE_LOGIN_INPUTS_INVALID"));
    };
    let package_name = source.package_name.clone();
    let package_version = source.version.clone();
    let tarball = source.tarball;
    let (login_id, flow) = tokio::task::spawn_blocking(move || {
        crate::provider_host::package_login_start(
            &tarball,
            &provider_id,
            input.method_index,
            &inputs,
            &package_name,
            &package_version,
            target,
        )
    })
    .await
    .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))?
    .map_err(|why| ApiError::new(502, "PACKAGE_LOGIN_FAILED").detail(&why))?;
    Ok(Json(json!({
        "login_id": login_id,
        "url": flow.url,
        "instructions": flow.instructions,
        "method": flow.method,
    })))
}

/// Poll one package sign-in. On the first `authorized` answer the success
/// payload is turned into an account and bound to the provider's connections;
/// later polls report the same account without creating another.
pub async fn poll(
    State(state): State<GatewayContext>,
    Path(login_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let snapshot = crate::provider_host::package_login_snapshot(&login_id)
        .ok_or_else(|| ApiError::new(404, "PACKAGE_LOGIN_NOT_FOUND"))?;
    if let Err(error) = crate::packages::execution_package(
        &state,
        &snapshot.package_name,
        &snapshot.package_version,
    ) {
        crate::provider_host::package_login_cancel(&login_id);
        return Err(error);
    }
    let mut account = Value::Null;
    if snapshot.status == "authorized" {
        if let Some(payload) = crate::provider_host::package_login_take_account(&login_id) {
            match save_oauth_account(
                &state,
                &snapshot.provider_id,
                &snapshot.package_name,
                &snapshot.package_version,
                &payload,
                snapshot.target.as_ref(),
            )
            .await
            {
                Ok((saved, sync)) => {
                    account = account_json(&saved, sync);
                    crate::provider_host::package_login_finish(&login_id);
                }
                Err(error) => {
                    // The credential is still in the host; let the operator retry
                    // the poll instead of starting the sign-in again.
                    crate::provider_host::package_login_release(&login_id);
                    return Ok(Json(json!({
                        "status": "failed",
                        "provider_id": snapshot.provider_id,
                        "error": error.body.error.message,
                    })));
                }
            }
        }
    }
    Ok(Json(json!({
        "status": snapshot.status,
        "provider_id": snapshot.provider_id,
        "url": snapshot.url,
        "instructions": snapshot.instructions,
        "method": snapshot.method,
        "error": snapshot.error,
        "account": account,
    })))
}

pub async fn cancel(Path(login_id): Path<String>) -> Json<Value> {
    crate::provider_host::package_login_cancel(&login_id);
    Json(json!({ "cancelled": true }))
}

/// Hand the code a `method:"code"` sign-in asked the operator to paste.
pub async fn submit_code(
    State(state): State<GatewayContext>,
    Path(login_id): Path<String>,
    Json(input): Json<LoginCodeInput>,
) -> Result<Json<Value>, ApiError> {
    let code = input.code.trim();
    if code.is_empty() || code.len() > 8192 {
        return Err(ApiError::new(400, "PACKAGE_LOGIN_CODE_REQUIRED"));
    }
    let snapshot = crate::provider_host::package_login_snapshot(&login_id)
        .ok_or_else(|| ApiError::new(404, "PACKAGE_LOGIN_NOT_FOUND"))?;
    if let Err(error) = crate::packages::execution_package(
        &state,
        &snapshot.package_name,
        &snapshot.package_version,
    ) {
        crate::provider_host::package_login_cancel(&login_id);
        return Err(error);
    }
    if !crate::provider_host::package_login_submit_code(&login_id, code) {
        return Err(ApiError::new(404, "PACKAGE_LOGIN_NOT_FOUND"));
    }
    Ok(Json(json!({ "status": "submitted" })))
}

/// Store an API key a package's `api` method asked for, as the account its
/// `auth.loader` expects (`{type:"api", key, …prompts}`).
pub async fn account(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<ApiAccountInput>,
) -> Result<Json<Value>, ApiError> {
    if input.provider_id.trim().is_empty() {
        return Err(ApiError::new(400, "PROVIDER_ID_REQUIRED"));
    }
    let key = input.key.trim();
    if key.is_empty() || key.len() > 8192 {
        return Err(ApiError::new(400, "PACKAGE_API_KEY_REQUIRED"));
    }
    let source = load_source(&state, &id)?;
    let provider_id = input.provider_id.trim().to_owned();
    let target = source.login_target(&state, input.connection_id.as_deref(), &provider_id)?;
    let (provider_name, method) = method_meta(&source, &provider_id, input.method_index).await?;
    if method.get("type").and_then(Value::as_str) != Some("api") {
        return Err(ApiError::new(400, "PACKAGE_LOGIN_NOT_API"));
    }
    let inputs = if input.inputs.is_null() {
        json!({})
    } else if input.inputs.is_object() {
        input.inputs
    } else {
        return Err(ApiError::new(400, "PACKAGE_LOGIN_INPUTS_INVALID"));
    };
    let mut auth = inputs.clone();
    if let Some(object) = auth.as_object_mut() {
        object.insert("type".into(), json!("api"));
        object.insert("key".into(), json!(key));
        // Packages read prompt answers from the top level or from `metadata`;
        // keeping both costs nothing and matches every shape we have inspected.
        object.insert("metadata".into(), inputs);
    } else {
        auth = json!({ "type": "api", "key": key, "metadata": inputs });
    }
    let label = method
        .get("label")
        .and_then(Value::as_str)
        .filter(|label| !label.is_empty())
        .unwrap_or("API key");
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(120).collect::<String>())
        .unwrap_or_else(|| {
            format!("{provider_name} · {label}")
                .chars()
                .take(120)
                .collect()
        });
    let package_ref = PackageAuthRef {
        name: source.package_name,
        version: source.version,
        provider_id: provider_id.clone(),
    };
    let (saved, sync) = save_account(
        &state,
        &provider_id,
        &name,
        key,
        None,
        None,
        auth,
        Some(package_ref),
        target.as_ref(),
    )
    .await?;
    Ok(Json(account_json(&saved, sync)))
}

async fn save_oauth_account(
    state: &GatewayContext,
    provider_id: &str,
    package_name: &str,
    package_version: &str,
    payload: &Value,
    target: Option<&LoginTarget>,
) -> Result<(SubscriptionAccount, Option<Value>), ApiError> {
    let access = payload
        .get("access")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if access.is_empty() {
        return Err(ApiError::new(502, "PACKAGE_LOGIN_NO_CREDENTIAL"));
    }
    let refresh = payload.get("refresh").map(|value| {
        value
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| value.to_string())
    });
    let expires = payload
        .get("expires")
        .and_then(Value::as_u64)
        .filter(|expires| *expires > 0);
    let name = ["accountId", "email", "name", "uid"]
        .iter()
        .find_map(|key| payload.get(*key).and_then(Value::as_str))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(provider_id)
        .chars()
        .take(120)
        .collect::<String>();
    let mut auth = payload.clone();
    if let Some(object) = auth.as_object_mut() {
        object.insert("type".into(), json!("oauth"));
    }
    let package_ref = PackageAuthRef {
        name: package_name.to_owned(),
        version: package_version.to_owned(),
        provider_id: provider_id.to_owned(),
    };
    save_account(
        state,
        provider_id,
        &name,
        &access,
        refresh,
        expires,
        auth,
        Some(package_ref),
        target,
    )
    .await
}

// One account's whole credential shape in one call: splitting it would mean
// threading a half-built struct through the same path, which is worse to read.
#[allow(clippy::too_many_arguments)]
async fn save_account(
    state: &GatewayContext,
    provider_id: &str,
    name: &str,
    access: &str,
    refresh: Option<String>,
    expires_at: Option<u64>,
    package_auth: Value,
    package_ref: Option<PackageAuthRef>,
    target: Option<&LoginTarget>,
) -> Result<(SubscriptionAccount, Option<Value>), ApiError> {
    let account_id = new_id("acct_");
    let credential = StoredSubscriptionCredential {
        platform: provider_id.to_owned(),
        access_token: access.to_owned(),
        refresh_token: refresh,
        expires_at,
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
        package_auth: Some(package_auth),
        package_ref,
    };
    let encrypted = state
        .vault
        .encrypt(
            &serde_json::to_string(&credential)
                .map_err(|_| ApiError::new(500, "PACKAGE_LOGIN_CREDENTIAL_INVALID"))?,
            &account_id,
        )
        .map_err(ApiError::vault)?;
    let now = now_ms();
    let account = SubscriptionAccount {
        id: account_id.clone(),
        platform: provider_id.to_owned(),
        name: name.to_owned(),
        status: "active".into(),
        expires_at,
        last_refresh_at: Some(now),
        last_refresh_error: None,
        linked_sources: 0,
        linked_source_ids: Vec::new(),
        created_at: now,
        updated_at: now,
    };
    state
        .store
        .create_subscription(&account, encrypted)
        .map_err(ApiError::storage)?;
    let sync = bind_login_account(state, target, &account_id);
    let sync = sync_bound_models(state, sync).await;
    Ok((account, sync))
}

/// Pull the freshly bound connections' catalogues, so signing in ends with models
/// instead of an empty list the operator has to refresh by hand. Best effort and
/// never fatal: the account is already stored, and a catalogue refusal is a
/// separate, retryable fact.
pub(crate) async fn sync_bound_models(
    state: &GatewayContext,
    sync: Option<Value>,
) -> Option<Value> {
    let mut value = sync?;
    let connections = value.get_mut("connections")?.as_array_mut()?;
    let entries = std::mem::take(connections);
    let mut out = Vec::with_capacity(entries.len());
    for mut entry in entries {
        if entry.get("status").and_then(Value::as_str) == Some("bound") {
            if let Some(id) = entry
                .get("connection_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
            {
                if let Ok(Some(connection)) = state.store.provider_connection(&id) {
                    let outcome = if !connection.enabled
                        || !connection.capabilities.iter().any(|cap| cap == "models")
                    {
                        json!({ "status": "skipped" })
                    } else {
                        match crate::provider_connections::sync_models(state, &connection).await {
                            Ok(models) => {
                                json!({ "status": "synced", "model_count": models.len() })
                            }
                            Err(error) => {
                                json!({ "status": "failed", "error_code": error.body.error.code })
                            }
                        }
                    };
                    if let Some(object) = entry.as_object_mut() {
                        object.insert("model_sync".into(), outcome);
                    }
                }
            }
        }
        out.push(entry);
    }
    *value.get_mut("connections")? = Value::Array(out);
    Some(value)
}

fn account_json(account: &SubscriptionAccount, sync: Option<Value>) -> Value {
    let mut value = serde_json::to_value(account).unwrap_or(Value::Null);
    if let (Some(object), Some(sync)) = (value.as_object_mut(), sync) {
        object.insert("connection_sync".into(), sync);
    }
    value
}
