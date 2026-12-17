//! Provider connection registry (G1).
//!
//! A connection pins one implementation to one site and account reference. It
//! does not route requests yet; G2 consumes these rows. Nothing here reads or
//! returns credential bytes: only an opaque Vault reference is accepted.
use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use gateway_domain::{
    new_id, now_ms, AuthKind, ProviderConnection, ProviderConnectionModel, Source,
};
use serde::Deserialize;
use serde_json::{json, Value};

const CAPABILITIES: &[&str] = &[
    "chat",
    "stream",
    "tools",
    "models",
    "auth",
    "usage",
    "checkin",
    "middleware",
    "hooks",
    "page",
    "agent",
    "search",
    "tool",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageRefInput {
    pub name: String,
    pub version: String,
    pub sha256: String,
    /// Fingerprint of the exact package content the host was tested against.
    /// Required: version + digest alone do not say which execution contract ran.
    pub execution_fingerprint: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionInput {
    pub provider_id: String,
    pub display_name: String,
    pub site: Option<String>,
    /// `first_party` or `package`.
    pub implementation_kind: String,
    pub implementation_id: Option<String>,
    pub package: Option<PackageRefInput>,
    pub base_url: Option<String>,
    /// Explicit opt-in for a loopback/private base URL; never inferred.
    #[serde(default)]
    pub allow_private: bool,
    pub auth_kind: String,
    pub credential_ref: Option<String>,
    /// Write-only direct credential (API key). Stored encrypted in the Vault
    /// envelope, never returned. Mutually exclusive with `credential_ref`.
    pub secret: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub enabled: bool,
    /// Models this connection serves, for a provider whose vendor has no model
    /// list endpoint (Cloudflare's OpenAI-compatible path answers 405 to
    /// `/models`). Declared names seed the connection catalogue exactly like a
    /// static manifest's list; a later sync merges the vendor's answer on top.
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionPatch {
    pub capabilities: Option<Vec<String>>,
    pub credential_ref: Option<String>,
    pub base_url: Option<String>,
    pub enabled: Option<bool>,
    pub checkin_enabled: Option<bool>,
    /// Write-only direct credential. Setting one on a connection bound to an
    /// account is refused unless the caller also clears the binding, because
    /// the account would otherwise win and the key would be silently ignored.
    pub secret: Option<String>,
    pub auth_kind: Option<String>,
    /// Pin a package connection to its current version (`true` stops it
    /// following later active-version switches, including when it is on the
    /// active version now); `false` releases the pin so it follows again.
    /// Not a field of the connection row: stored as an explicit pin.
    pub package_pin: Option<bool>,
}

pub async fn list(
    State(state): State<GatewayContext>,
) -> Result<Json<Vec<ProviderConnection>>, ApiError> {
    state
        .store
        .provider_connections()
        .map(Json)
        .map_err(ApiError::storage)
}

pub async fn get(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<ProviderConnection>, ApiError> {
    load(&state, &id).map(Json)
}

/// Per-connection catalogue size and freshness, for the Providers list.
///
/// The list row has to say "7 models · synced 3m ago" without a request per row;
/// one aggregate avoids 33 round trips merely to draw a page.
pub async fn summary(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let connections = state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?;
    let models = state
        .store
        .provider_connection_models_all()
        .map_err(ApiError::storage)?;
    let rows: Vec<Value> = connections
        .iter()
        .map(|connection| {
            let rows = models.get(&connection.id).map(Vec::as_slice).unwrap_or(&[]);
            json!({
                "connection_id": connection.id,
                "models": rows.len(),
                "last_synced_at": rows.iter().filter_map(|row| row.fetched_at).max(),
            })
        })
        .collect();
    Ok(Json(json!({ "connections": rows })))
}

pub async fn create(
    State(state): State<GatewayContext>,
    Json(input): Json<ConnectionInput>,
) -> Result<(StatusCode, Json<ProviderConnection>), ApiError> {
    let provider_id = validated_provider_id(&input.provider_id)?;
    let display_name = required_trimmed(&input.display_name, 120, "INVALID_DISPLAY_NAME")?;
    let site = clean_site(input.site.as_deref())?;
    let auth_kind = validated_auth_kind(&input.auth_kind)?;
    let credential_ref = clean_credential_ref(input.credential_ref.as_deref())?;
    let base_url = clean_base_url(input.base_url.as_deref())?;
    let capabilities = validated_capabilities(&input.capabilities)?;
    let declared_models = validated_models(&input.models)?;
    let secret = clean_secret(input.secret.as_deref())?;
    if secret.is_some() && credential_ref.is_some() {
        return Err(ApiError::new(400, "CREDENTIAL_SOURCE_CONFLICT"));
    }
    if secret.is_some() && auth_kind == "none" {
        return Err(ApiError::new(400, "SECRET_NOT_ALLOWED"));
    }
    let has_secret = secret.is_some();

    let (
        implementation_kind,
        implementation_id,
        package_name,
        package_version,
        package_sha256,
        execution_fingerprint,
    ) = match input.implementation_kind.as_str() {
        "first_party" => {
            if input.package.is_some() {
                return Err(ApiError::new(400, "IMPLEMENTATION_SHAPE_INVALID"));
            }
            let id = input
                .implementation_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| ApiError::new(400, "IMPLEMENTATION_ID_REQUIRED"))?;
            if !valid_slug(id, 64) {
                return Err(ApiError::new(400, "IMPLEMENTATION_ID_INVALID"));
            }
            (
                "first_party".to_owned(),
                Some(id.to_owned()),
                None,
                None,
                None,
                None,
            )
        }
        "package" => {
            if input.implementation_id.is_some() {
                return Err(ApiError::new(400, "IMPLEMENTATION_SHAPE_INVALID"));
            }
            let package = input
                .package
                .as_ref()
                .ok_or_else(|| ApiError::new(400, "PACKAGE_IDENTITY_REQUIRED"))?;
            let name = required_trimmed(&package.name, 214, "INVALID_PACKAGE_NAME")?;
            let version = required_trimmed(&package.version, 64, "INVALID_PACKAGE_VERSION")?;
            if name.chars().any(char::is_whitespace) || version.chars().any(char::is_whitespace) {
                return Err(ApiError::new(400, "PACKAGE_IDENTITY_INVALID"));
            }
            let sha256 = package.sha256.trim().to_ascii_lowercase();
            if sha256.len() != 64 || !sha256.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(ApiError::new(400, "PACKAGE_DIGEST_INVALID"));
            }
            let fingerprint = required_trimmed(
                &package.execution_fingerprint,
                128,
                "EXECUTION_FINGERPRINT_REQUIRED",
            )?;
            // A package connection may only point at the exact installed
            // artefact: name, version and content digest must all agree.
            let installed = state
                .store
                .installed_package_by_version(&name, &version)
                .map_err(ApiError::storage)?
                .ok_or_else(|| ApiError::new(422, "PACKAGE_NOT_INSTALLED"))?;
            if installed.sha256.to_ascii_lowercase() != sha256 {
                return Err(ApiError::new(422, "PACKAGE_IDENTITY_MISMATCH"));
            }
            // The fingerprint must be the one this exact artefact derives.
            // Accepting any string made it a label nobody could check.
            let expected = crate::packages::execution_fingerprint_for(
                &installed.package,
                &installed.version,
                &installed.sha256,
            );
            if fingerprint != expected {
                return Err(ApiError::new(422, "EXECUTION_FINGERPRINT_MISMATCH")
                    .detail("the execution fingerprint does not match this package version"));
            }
            (
                "package".to_owned(),
                None,
                Some(name),
                Some(version),
                Some(sha256),
                Some(fingerprint),
            )
        }
        _ => return Err(ApiError::new(400, "IMPLEMENTATION_KIND_INVALID")),
    };

    // One Provider/site may not carry two different implementations. Multiple
    // connections with the same implementation remain valid (separate accounts).
    let existing = state
        .store
        .provider_connections_for(&provider_id)
        .map_err(ApiError::storage)?;
    for connection in existing.iter().filter(|connection| {
        connection.site.as_deref().unwrap_or("") == site.as_deref().unwrap_or("")
    }) {
        if !same_implementation(
            connection,
            &implementation_kind,
            implementation_id.as_deref(),
            package_name.as_deref(),
            package_version.as_deref(),
            package_sha256.as_deref(),
            execution_fingerprint.as_deref(),
        ) {
            return Err(ApiError::new(409, "PROVIDER_IMPLEMENTATION_CONFLICT"));
        }
    }

    let status = if !input.enabled {
        "disabled"
    } else if auth_kind != "none" && credential_ref.is_none() && !has_secret {
        "unconfigured"
    } else {
        "ready"
    };
    let now = now_ms();
    let id = new_id("pc_");
    let encrypted_secret = match secret {
        Some(secret) => Some(state.vault.encrypt(&secret, &id).map_err(ApiError::vault)?),
        None => None,
    };
    let connection = ProviderConnection {
        id,
        provider_id,
        display_name,
        site,
        implementation_kind,
        implementation_id,
        package_name,
        package_version,
        package_sha256,
        execution_fingerprint,
        base_url,
        allow_private: input.allow_private,
        auth_kind,
        credential_ref,
        capabilities,
        enabled: input.enabled,
        status: status.to_owned(),
        last_error: None,
        revision: 1,
        created_at: now,
        updated_at: now,
        checkin_enabled: true,
    };
    state
        .store
        .create_provider_connection(&connection, encrypted_secret.as_deref())
        .map_err(ApiError::storage)?;
    // A platform whose catalogue is a fixed manifest has nothing to fetch, and a
    // provider whose vendor has no `/models` (Cloudflare's OpenAI-compatible
    // endpoint answers 405) has nothing to fetch either. Seed both, and let a
    // declared list add to a manifest's own. A later sync merges the vendor's
    // answer on top; it never removes these rows on a failed attempt.
    let mut seeded: Vec<ProviderConnectionModel> = Vec::new();
    if connection.implementation_kind == "first_party" {
        if let Some(provider) = state.providers.get(&connection.provider_id) {
            if provider.static_models {
                for model in &provider.models {
                    if !seeded.iter().any(|row| &row.model == model) {
                        seeded.push(declared_model_row(model, now));
                    }
                }
            }
        }
    }
    for model in &declared_models {
        if !seeded.iter().any(|row| &row.model == model) {
            seeded.push(declared_model_row(model, now));
        }
    }
    if !seeded.is_empty() {
        state
            .store
            .replace_provider_connection_models(&connection.id, &seeded)
            .map_err(ApiError::storage)?;
    }
    Ok((StatusCode::CREATED, Json(connection)))
}

/// A catalogue row for a model the connection declared rather than the vendor.
fn declared_model_row(model: &str, now: u64) -> ProviderConnectionModel {
    ProviderConnectionModel {
        model: model.to_owned(),
        display_name: None,
        owned_by: None,
        context_window: None,
        max_output_tokens: None,
        modalities: vec!["text".into()],
        reasoning: false,
        free: false,
        rate: 0.0,
        cost: None,
        status: "available".into(),
        fetched_at: Some(now),
        first_seen_at: now,
        last_seen_at: now,
    }
}

pub async fn update(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<ConnectionPatch>,
) -> Result<Json<ProviderConnection>, ApiError> {
    let existing = state
        .store
        .provider_connection(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PROVIDER_CONNECTION_NOT_FOUND"))?;
    if input.capabilities.is_none()
        && input.credential_ref.is_none()
        && input.base_url.is_none()
        && input.enabled.is_none()
        && input.checkin_enabled.is_none()
        && input.secret.is_none()
        && input.auth_kind.is_none()
        && input.package_pin.is_none()
    {
        return Err(ApiError::new(400, "EMPTY_CONNECTION_PATCH"));
    }
    let auth_kind = match input.auth_kind.as_deref() {
        Some(kind) => validated_auth_kind(kind)?,
        None => existing.auth_kind.clone(),
    };
    let secret = match input.secret.as_deref() {
        // An empty string is not "clear the key": that would leave a connection
        // whose auth_kind promises a credential with none. Say so instead.
        Some(value) if value.trim().is_empty() => {
            return Err(ApiError::new(400, "SECRET_INVALID")
                .detail("a new secret cannot be empty; omit the field to keep the current one"));
        }
        value => clean_secret(value)?,
    };
    if secret.is_some() && auth_kind == "none" {
        return Err(ApiError::new(400, "SECRET_NOT_ALLOWED"));
    }
    let capabilities = match &input.capabilities {
        Some(capabilities) => validated_capabilities(capabilities)?,
        None => existing.capabilities.clone(),
    };
    let credential_ref = match input.credential_ref.as_deref() {
        Some(value) => clean_credential_ref(Some(value))?,
        None => existing.credential_ref.clone(),
    };
    if secret.is_some() && credential_ref.is_some() {
        return Err(ApiError::new(400, "CREDENTIAL_SOURCE_CONFLICT")
            .detail("this connection is bound to an account; the account wins, so a new key would be ignored"));
    }
    let base_url = match input.base_url.as_deref() {
        Some(value) => clean_base_url(Some(value))?,
        None => existing.base_url.clone(),
    };
    let enabled = input.enabled.unwrap_or(existing.enabled);
    // A direct API key is stored as a secret, not as a `credential_ref`. Checking
    // only the reference marked such a connection `unconfigured` on the next PATCH
    // — toggling an unrelated switch (e.g. auto check-in) demoted a working
    // connection. Create already counts the secret; update must agree with it.
    let has_secret = secret.is_some()
        || state
            .store
            .provider_connection_secret(&id)
            .map_err(ApiError::storage)?
            .is_some();
    let status = if !enabled {
        "disabled"
    } else if auth_kind != "none" && credential_ref.is_none() && !has_secret {
        "unconfigured"
    } else {
        "ready"
    };
    let changed = state
        .store
        .update_provider_connection(
            &id,
            &capabilities,
            input.capabilities.is_some(),
            credential_ref.as_deref(),
            base_url.as_deref(),
            enabled,
            status,
            now_ms(),
        )
        .map_err(ApiError::storage)?;
    if !changed {
        return Err(ApiError::new(404, "PROVIDER_CONNECTION_NOT_FOUND"));
    }
    if auth_kind != existing.auth_kind {
        state
            .store
            .set_provider_connection_auth_kind(&id, &auth_kind, now_ms())
            .map_err(ApiError::storage)?;
    }
    if let Some(secret) = secret {
        let encrypted = state.vault.encrypt(&secret, &id).map_err(ApiError::vault)?;
        state
            .store
            .set_provider_connection_secret(&id, &encrypted)
            .map_err(ApiError::storage)?;
    }
    if let Some(checkin_enabled) = input.checkin_enabled {
        state
            .store
            .set_provider_connection_checkin(&id, checkin_enabled, now_ms())
            .map_err(ApiError::storage)?;
    }
    if let Some(pin) = input.package_pin {
        if !state
            .store
            .set_provider_connection_package_pin(&id, pin, now_ms())
            .map_err(ApiError::storage)?
        {
            return Err(ApiError::new(404, "PROVIDER_CONNECTION_NOT_FOUND"));
        }
    }
    state
        .store
        .provider_connection(&id)
        .map_err(ApiError::storage)?
        .map(Json)
        .ok_or_else(|| ApiError::new(404, "PROVIDER_CONNECTION_NOT_FOUND"))
}

pub async fn models(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    let connection = load(&state, &id)?;
    require_capability(&connection, "models")?;
    let rows = state
        .store
        .provider_connection_models(&connection.id)
        .map_err(ApiError::storage)?;
    // The effective price rides along so the console can answer "can this model
    // be costed at all" without asking per row. `source` says which half of the
    // rule supplied it, because a wrong price is easier to spot when its origin
    // is visible.
    Ok(Json(
        rows.into_iter()
            .map(|model| {
                let mut value = serde_json::to_value(&model).unwrap_or(serde_json::Value::Null);
                if let Some((price, source)) =
                    crate::prices::priced_for(&state, &connection.id, &model.model)
                {
                    value["price"] = serde_json::json!({
                        "input": price.base.input,
                        "output": price.base.output,
                        "cache_read": price.base.cache_read,
                        "cache_write": price.base.cache_write,
                        "over_200k": price.over_200k.map(|over| serde_json::json!({
                            "input": over.input,
                            "output": over.output,
                            "cache_read": over.cache_read,
                            "cache_write": over.cache_write,
                        })),
                        "source": match source {
                            crate::prices::Source::Catalogue => "catalogue",
                            crate::prices::Source::Snapshot => "models.dev",
                        },
                    });
                }
                value
            })
            .collect(),
    ))
}

/// Refresh one connection's catalogue. The handler checks that the connection is
/// enabled and approves `models`; the same core runs after a fresh login so the
/// operator sees the account's models without a second click.
pub async fn sync(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Vec<ProviderConnectionModel>>, ApiError> {
    let connection = load(&state, &id)?;
    require_capability(&connection, "models")?;
    if !connection.enabled {
        return Err(ApiError::new(409, "CONNECTION_DISABLED"));
    }
    Ok(Json(sync_models(&state, &connection).await?))
}

/// Fetch and persist one connection's catalogue. A failure keeps the last-good
/// rows and records the error code, never an empty success.
pub(crate) async fn sync_models(
    state: &GatewayContext,
    connection: &ProviderConnection,
) -> Result<Vec<ProviderConnectionModel>, ApiError> {
    let token = connection_token(state, connection).await?;
    if connection.auth_kind != "none" && token.is_none() {
        return Err(ApiError::new(422, "CONNECTION_CREDENTIAL_MISSING"));
    }
    let now = now_ms();
    let mut discovered_base_url = None;
    let (models, wires): (Vec<ProviderConnectionModel>, Vec<(String, String)>) =
        if connection.implementation_kind == "package" {
            let installed = crate::packages::connection_package(state, connection)?;
            let tarball = state
                .store
                .installed_package_tarball(&installed.id)
                .map_err(ApiError::storage)?
                .ok_or_else(|| ApiError::new(404, "PACKAGE_NOT_FOUND"))?;
            // A signed-in account's own list is the truth. Magpie asks
            // `provider.models(provider, {auth})` and only falls back to the static
            // config; asking the package's descriptor first used to hand the
            // operator tier names the vendor no longer serves (Qoder CN).
            //
            // The hook runs in the Node host because a package that imports node:*
            // cannot sign its catalogue request in QuickJS.
            if connection.credential_ref.is_some() {
                let auth = connection_package_auth(state, connection).await?;
                let pid = connection.provider_id.clone();
                let tb = tarball.clone();
                let listed = tokio::task::spawn_blocking(move || {
                    crate::provider_host::package_hook(&tb, &pid, &auth, "models", &json!({}))
                })
                .await
                .ok()
                .flatten();
                if let Some(rows) = listed
                    .as_ref()
                    .and_then(|listed| listed.get("models"))
                    .and_then(Value::as_array)
                    .filter(|rows| !rows.is_empty())
                {
                    // Feed the same mapper the rest of sync uses, so free/rate and
                    // last-good handling stays in one place.
                    let mapped = package_model_rows(rows);
                    return sync_from_rows(state, connection, mapped, now);
                }
            }
            let payload = match crate::provider_host::package_describe(tarball.clone()).await {
                Ok(provider) => {
                    // A-type: the package owns the config; Rust transports. Fill an
                    // empty base URL from the descriptor without overwriting one the
                    // operator typed.
                    discovered_base_url = provider
                        .get("base_url")
                        .and_then(Value::as_str)
                        .filter(|value| !value.trim().is_empty())
                        .map(str::to_owned);
                    provider
                        .get("models")
                        .cloned()
                        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()))
                }
                Err(_describe_error) => {
                    // The provider's models.dev entries seed `provider.models`, as
                    // the reference starts a plugin from its catalogue entry.
                    let catalog = state
                        .store
                        .catalog_models(&connection.provider_id)
                        .map(|models| serde_json::Value::Object(models.into_iter().collect()))
                        .unwrap_or_else(|_| serde_json::json!({}));
                    match crate::provider_host::package_models(
                        tarball,
                        token.clone().unwrap_or_default(),
                        catalog,
                    )
                    .await
                    {
                        Ok(payload) => payload,
                        Err(api) => {
                            let _ = state.store.record_catalogue_error(
                                &connection.id,
                                connection.revision,
                                &api.body.error.code,
                                now,
                            );
                            return Err(api);
                        }
                    }
                }
            };
            payload
                .as_array()
                .map(|entries| {
                    let rows = entries
                        .iter()
                        .filter_map(|entry| {
                            entry
                                .get("id")
                                .and_then(serde_json::Value::as_str)
                                .map(|id| connection_model_from_catalog(id, entry, now))
                        })
                        .collect();
                    (rows, model_wires(entries))
                })
                .unwrap_or_default()
        } else if connection.implementation_kind == "first_party" {
            // The same transport view the chat path uses: a catalogue-named platform
            // keeps its own signed catalogue reader, a hand-typed endpoint the generic
            // OpenAI one. Sharing it keeps sync and chat from disagreeing.
            let (source, _) = connection_transport(state, connection).await?;
            let profile = crate::sources::transport_profile(state, &source)?;
            match state
                .relay
                .models_detailed_with_profile(&source, token.as_deref(), &profile)
                .await
            {
                Ok(catalog) => (
                    catalog
                        .iter()
                        .map(|entry| connection_model_from_catalog(&entry.id, &entry.raw, now))
                        .collect(),
                    Vec::new(),
                ),
                Err(error) => {
                    let api: ApiError = error.into();
                    let _ = state.store.record_catalogue_error(
                        &connection.id,
                        connection.revision,
                        &api.body.error.code,
                        now,
                    );
                    return Err(api);
                }
            }
        } else {
            return Err(ApiError::new(422, "IMPLEMENTATION_NOT_RUNNABLE"));
        };
    persist_models(
        state,
        connection,
        models,
        &wires,
        discovered_base_url.as_deref(),
        now,
    )
}

/// Store one synced catalogue and its wire map against the same connection revision.
fn persist_models(
    state: &GatewayContext,
    connection: &ProviderConnection,
    models: Vec<ProviderConnectionModel>,
    wires: &[(String, String)],
    discovered_base_url: Option<&str>,
    now: u64,
) -> Result<Vec<ProviderConnectionModel>, ApiError> {
    if models.is_empty() {
        let _ = state.store.record_catalogue_error(
            &connection.id,
            connection.revision,
            "CONNECTION_CATALOGUE_EMPTY",
            now,
        );
        return Err(ApiError::new(502, "CONNECTION_CATALOGUE_EMPTY"));
    }
    if !state
        .store
        .commit_provider_catalogue(connection, &models, wires, discovered_base_url, now)
        .map_err(ApiError::storage)?
    {
        return Err(ApiError::new(409, "CONNECTION_CATALOGUE_STALE"));
    }
    state
        .store
        .provider_connection_models(&connection.id)
        .map_err(ApiError::storage)
}

/// Package model rows as the shared mapper reads them: `{id, ...}` becomes
/// `{model: id, ...}` so one last-good/free/rate path serves both sources.
fn package_model_rows(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .map(|row| {
            let mut object = row.clone();
            if let Some(map) = object.as_object_mut() {
                let id = map
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                map.insert("model".into(), json!(id));
            }
            object
        })
        .collect()
}

/// Persist a package-owned model list (its own models hook answered with rows).
fn sync_from_rows(
    state: &GatewayContext,
    connection: &ProviderConnection,
    rows: Vec<Value>,
    now: u64,
) -> Result<Vec<ProviderConnectionModel>, ApiError> {
    let models: Vec<ProviderConnectionModel> = rows
        .iter()
        .filter_map(|row| {
            row.get("id")
                .and_then(Value::as_str)
                .map(|id| connection_model_from_catalog(id, row, now))
        })
        .collect();
    let wires = model_wires(&rows);
    persist_models(state, connection, models, &wires, None, now)
}

/// The declared wire for every catalogue row that names one.
///
/// The default (OpenAI-compatible) is not stored: an absent row is that default,
/// so a package that never declares `api.npm` behaves exactly as before.
fn model_wires(rows: &[Value]) -> Vec<(String, String)> {
    rows.iter()
        .filter_map(|row| {
            let id = row.get("id").and_then(Value::as_str)?;
            let wire = row.get("wire").and_then(Value::as_str)?;
            Some((id.to_owned(), wire.to_owned()))
        })
        .collect()
}

fn load(state: &GatewayContext, id: &str) -> Result<ProviderConnection, ApiError> {
    state
        .store
        .provider_connection(id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "PROVIDER_CONNECTION_NOT_FOUND"))
}

fn require_capability(connection: &ProviderConnection, capability: &str) -> Result<(), ApiError> {
    if connection
        .capabilities
        .iter()
        .any(|approved| approved == capability)
    {
        Ok(())
    } else {
        Err(ApiError::new(403, "CAPABILITY_NOT_APPROVED"))
    }
}

/// Build the transport view of a connection and resolve its credential. The
/// returned Source is ephemeral: it is never stored and its id is the
/// connection id, so attempts and request records are attributed correctly.
pub(crate) async fn connection_transport(
    state: &GatewayContext,
    connection: &ProviderConnection,
) -> Result<(Source, Option<String>), ApiError> {
    let token = connection_token(state, connection).await?;
    let base_url = connection.base_url.clone().unwrap_or_default();
    let models = state
        .store
        .provider_connection_models(&connection.id)
        .map_err(ApiError::storage)?
        .into_iter()
        .map(|entry| entry.model)
        .collect();
    // A first-party implementation named by the catalogue (qoder, orcaterm, …)
    // owns its own protocol adapter; the generic OpenAI shape is only the default
    // for a hand-typed endpoint. Using the platform's plugin keeps the signed
    // request and envelope stream the reference client speaks.
    let catalogue = state.providers.get(&connection.provider_id);
    let plugin_id = match connection.implementation_id.as_deref() {
        Some("openai-compatible") | None => "openai-compatible".to_owned(),
        Some(other) => other.to_owned(),
    };
    let plugin_id = if plugin_id == "openai-compatible" {
        catalogue
            .as_ref()
            .map(|provider| provider.plugin_id.clone())
            .unwrap_or(plugin_id)
    } else {
        plugin_id
    };
    let base_url = if base_url.trim().is_empty() {
        catalogue
            .as_ref()
            .map(|provider| provider.base_url.clone())
            .unwrap_or(base_url)
    } else {
        base_url
    };
    if base_url.trim().is_empty() && connection.implementation_kind != "package" {
        return Err(ApiError::new(422, "CONNECTION_BASE_URL_MISSING"));
    }
    let source = Source {
        id: connection.id.clone(),
        name: connection.display_name.clone(),
        base_url,
        auth_kind: if token.is_some() {
            AuthKind::Bearer
        } else {
            AuthKind::None
        },
        plugin_id,
        provider_id: Some(connection.provider_id.clone()),
        enabled: true,
        allow_private: connection.allow_private,
        is_demo: false,
        models,
        has_secret: token.is_some(),
        status: "ok".into(),
        last_error: None,
        updated_at: now_ms(),
    };
    Ok((source, token))
}

pub(crate) async fn connection_token(
    state: &GatewayContext,
    connection: &ProviderConnection,
) -> Result<Option<String>, ApiError> {
    if connection.implementation_kind == "package" {
        crate::packages::connection_package(state, connection)?;
    }
    if let Some(account_id) = connection.credential_ref.as_deref() {
        return crate::subscriptions::subscription_token(state, account_id)
            .await
            .map(Some);
    }
    match state
        .store
        .provider_connection_secret(&connection.id)
        .map_err(ApiError::storage)?
    {
        Some(encrypted) => Ok(Some(
            state
                .vault
                .decrypt(&encrypted, &connection.id)
                .map_err(ApiError::vault)?,
        )),
        None => Ok(None),
    }
}

fn connection_model_from_catalog(
    id: &str,
    raw: &serde_json::Value,
    now: u64,
) -> ProviderConnectionModel {
    let text = |key: &str| {
        raw.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let number = |key: &str| raw.get(key).and_then(serde_json::Value::as_u64);
    let modalities = raw
        .get("modalities")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_else(|| vec!["text".into()]);
    ProviderConnectionModel {
        model: id.to_owned(),
        display_name: text("display_name").or_else(|| text("name")),
        owned_by: text("owned_by"),
        context_window: number("context_window").or_else(|| number("context_length")),
        max_output_tokens: number("max_output_tokens"),
        modalities,
        reasoning: raw
            .get("reasoning")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        free: raw
            .get("free")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        rate: raw
            .get("rate")
            .and_then(serde_json::Value::as_f64)
            .or_else(|| raw.get("price_factor").and_then(serde_json::Value::as_f64))
            .unwrap_or(0.0),
        // The catalogue's own price, in both shapes the ecosystem uses (see
        // `prices::cost_from_json`). Absent means "not declared", not free.
        cost: raw.get("cost").and_then(crate::prices::cost_from_json),
        status: "available".into(),
        fetched_at: Some(now),
        first_seen_at: now,
        last_seen_at: now,
    }
}

pub async fn delete(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if state
        .store
        .delete_provider_connection(&id)
        .map_err(ApiError::storage)?
    {
        // The reading and any cooldown describe a row that no longer exists; a
        // later connection reusing the id must not inherit either.
        let _ = state.store.delete_connection_allowance(&id);
        state.allowances.forget(&id);
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::new(404, "PROVIDER_CONNECTION_NOT_FOUND"))
    }
}

fn validated_provider_id(value: &str) -> Result<String, ApiError> {
    let value = value.trim();
    if value.is_empty() || value.len() > 64 || !valid_slug(value, 64) {
        return Err(ApiError::new(400, "PROVIDER_ID_INVALID"));
    }
    Ok(value.to_owned())
}

fn valid_slug(value: &str, max: usize) -> bool {
    value.len() <= max
        && value
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

fn required_trimmed(value: &str, max: usize, code: &'static str) -> Result<String, ApiError> {
    let value = value.trim();
    if value.is_empty() || value.len() > max {
        return Err(ApiError::new(400, code));
    }
    Ok(value.to_owned())
}

fn clean_site(value: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.len() > 120
        || value.chars().any(char::is_whitespace)
        || value.contains('/')
        || value.contains('\\')
        || value.contains("://")
    {
        return Err(ApiError::new(400, "SITE_INVALID"));
    }
    Ok(Some(value.to_ascii_lowercase()))
}

fn validated_auth_kind(value: &str) -> Result<String, ApiError> {
    let value = value.trim();
    if matches!(
        value,
        "none" | "api_key" | "oauth" | "device" | "cookie" | "static_token"
    ) {
        Ok(value.to_owned())
    } else {
        Err(ApiError::new(400, "AUTH_KIND_INVALID"))
    }
}

fn clean_secret(value: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(value) = value.filter(|value| !value.trim().is_empty()) else {
        return Ok(None);
    };
    if value.len() > 4096 || value.contains('\0') {
        return Err(ApiError::new(400, "SECRET_INVALID"));
    }
    Ok(Some(value.to_owned()))
}

fn clean_credential_ref(value: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.len() > 128
        || !value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
    {
        return Err(ApiError::new(400, "CREDENTIAL_REF_INVALID"));
    }
    Ok(Some(value.to_owned()))
}

fn clean_base_url(value: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let url = reqwest::Url::parse(value).map_err(|_| ApiError::new(400, "BASE_URL_INVALID"))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(ApiError::new(400, "BASE_URL_INVALID"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ApiError::new(400, "BASE_URL_INVALID"));
    }
    Ok(Some(value.to_owned()))
}

fn validated_capabilities(input: &[String]) -> Result<Vec<String>, ApiError> {
    if input.len() > 16 {
        return Err(ApiError::new(400, "CAPABILITIES_TOO_MANY"));
    }
    let mut out = Vec::new();
    for capability in input {
        let capability = capability.trim();
        if !CAPABILITIES.contains(&capability) {
            return Err(ApiError::new(400, "CAPABILITY_UNKNOWN"));
        }
        if !out.iter().any(|existing| existing == capability) {
            out.push(capability.to_owned());
        }
    }
    Ok(out)
}

/// Model names a connection declares when the vendor has no list endpoint.
///
/// Names are kept in the order written, trimmed, de-duplicated; they are
/// catalogue entries, not requests, so the only checks are shape and caps.
fn validated_models(input: &[String]) -> Result<Vec<String>, ApiError> {
    if input.len() > 256 {
        return Err(ApiError::new(422, "MODELS_TOO_MANY")
            .detail("a connection may declare at most 256 models"));
    }
    let mut out: Vec<String> = Vec::new();
    for model in input {
        let model = model.trim();
        if model.is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
            return Err(ApiError::new(400, "MODEL_NAME_INVALID")
                .detail("a model name is 1–200 bytes with no control characters"));
        }
        if !out.iter().any(|existing| existing == model) {
            out.push(model.to_owned());
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn same_implementation(
    connection: &ProviderConnection,
    kind: &str,
    implementation_id: Option<&str>,
    package_name: Option<&str>,
    package_version: Option<&str>,
    package_sha256: Option<&str>,
    execution_fingerprint: Option<&str>,
) -> bool {
    connection.implementation_kind == kind
        && connection.implementation_id.as_deref() == implementation_id
        && connection.package_name.as_deref() == package_name
        && connection.package_version.as_deref() == package_version
        && connection.package_sha256.as_deref() == package_sha256
        && connection.execution_fingerprint.as_deref() == execution_fingerprint
}
/// The `getAuth` object a package connection's hooks and chat should receive.
///
/// An account created by the package's own sign-in carries that object verbatim
/// (`{type:"api",key}` or `{type:"oauth",access,refresh,…}`); a first-party
/// account keeps the legacy `{type:"oauth",access}` shape. A connection with a
/// direct secret is an API key when its `auth_kind` says so, and a token
/// otherwise. Reducing every case to `access` broke package API-key providers.
pub(crate) async fn connection_package_auth(
    state: &GatewayContext,
    connection: &ProviderConnection,
) -> Result<Value, ApiError> {
    let credential = connection_token(state, connection).await?;
    if let Some(account_id) = connection.credential_ref.as_deref() {
        if let Some(auth) = crate::subscriptions::package_auth(state, account_id)? {
            return Ok(auth);
        }
        return Ok(json!({ "type": "oauth", "access": credential.unwrap_or_default() }));
    }
    let secret = credential.unwrap_or_default();
    if connection.auth_kind == "api_key" || connection.auth_kind == "static_token" {
        Ok(json!({ "type": "api", "key": secret }))
    } else {
        Ok(json!({ "type": "oauth", "access": secret }))
    }
}

/// Load a package-backed connection's installed tarball + bound credential, for
/// running one of the package's own hooks (usage/checkin/options/import).
async fn package_hook_ctx(
    state: &GatewayContext,
    id: &str,
) -> Result<(Vec<u8>, String, Value), ApiError> {
    let connection = load(state, id)?;
    if connection.implementation_kind != "package" {
        return Err(ApiError::new(422, "CONNECTION_NOT_PACKAGE"));
    }
    let installed = crate::packages::connection_package(state, &connection)?;
    let tarball = state
        .store
        .installed_package_tarball(&installed.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(422, "PACKAGE_NOT_INSTALLED"))?;
    let auth = connection_package_auth(state, &connection).await?;
    Ok((tarball, connection.provider_id.clone(), auth))
}

async fn run_hook(
    state: &GatewayContext,
    id: &str,
    op: &str,
    request: Value,
) -> Result<Json<Value>, ApiError> {
    let (tarball, provider_id, auth) = package_hook_ctx(state, id).await?;
    let op = op.to_owned();
    let result = tokio::task::spawn_blocking(move || {
        crate::provider_host::package_hook(&tarball, &provider_id, &auth, &op, &request)
    })
    .await
    .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))?
    .ok_or_else(|| ApiError::new(503, "PROVIDER_HOST_UNAVAILABLE"))?;
    Ok(Json(result))
}

/// The account's usage windows as the package's `auth.usage` hook reported them,
/// **from the cache**.
///
/// This used to run the hook on every request. That is a Node child process plus
/// a vendor round trip per console view, which is why the readings are now
/// refreshed in the background and served from memory. `read_at` and
/// `provenance` say how old the answer is and where it came from, so the console
/// can be honest instead of implying it just asked.
pub async fn usage(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let connection = load(&state, &id)?;
    Ok(Json(usage_body(&state, &connection)?))
}

/// Read the allowance now, store it, and return it.
///
/// The only path that runs the package's hook on demand. The background loop
/// keeps the cache warm; this exists for the console's explicit refresh and for
/// the moment right after a connection is created.
pub async fn refresh_usage(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let connection = load(&state, &id)?;
    if connection.implementation_kind == "package" {
        crate::packages::connection_package(&state, &connection)?;
    } else if !crate::allowance::can_read(&state, &connection) {
        // Nothing installed can speak this platform's quota API. Saying so is
        // better than a 200 with an empty list, which reads as "zero left".
        return Err(ApiError::new(422, "CONNECTION_HAS_NO_ALLOWANCE_READER"));
    }
    let _ = crate::allowance::refresh_now(&state, &connection).await;
    Ok(Json(usage_body(&state, &connection)?))
}

/// The one shape both usage endpoints answer with.
///
/// Shared on purpose: `usage` serves the cache and `refresh` fills it, but the
/// console stores the refresh result into the same query key. Two hand-written
/// bodies drifted once already (`refresh` had no wallet balance), and a console
/// that shows different fields depending on which button you pressed is worse
/// than showing none.
fn usage_body(state: &GatewayContext, connection: &ProviderConnection) -> Result<Value, ApiError> {
    let cached = state
        .store
        .connection_allowance(&connection.id)
        .map_err(ApiError::storage)?;
    let cached_value = cached
        .as_ref()
        .and_then(|reading| serde_json::from_str::<Value>(&reading.windows).ok());
    let windows = cached_value
        .as_ref()
        .and_then(|value| value.get("windows").cloned())
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let actions = cached_value
        .as_ref()
        .and_then(|value| value.get("actions").cloned())
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let reading = state.allowances.get(&connection.id);
    let summary = reading.as_ref().map(|reading| {
        json!({
            "known": reading.is_known(),
            "spent": reading.spent,
            "left_share": reading.left_share,
            "expires_at": reading.expires_at,
            "balance": reading.balance.as_ref().map(|(amount, unit)| json!({
                "amount": amount,
                "unit": unit,
            })),
        })
    });
    let readable = connection.implementation_kind == "package"
        || crate::allowance::can_read(state, connection);
    Ok(json!({
        "connection_id": connection.id,
        // Whether a reader exists at all. `provenance == "none"` with
        // `read_at == null` and `readable == true` means "not asked yet"; with
        // `readable == false` it means "nothing here can ask".
        "readable": readable,
        "read_at": cached.as_ref().map(|reading| reading.read_at),
        "provenance": cached
            .as_ref()
            .map(|reading| reading.provenance.clone())
            .unwrap_or_else(|| "none".to_owned()),
        "plan": cached.as_ref().and_then(|reading| reading.plan.clone()),
        "windows": windows,
        // Buttons from the last reading; they run only on a click.
        "actions": actions,
        "error": cached.as_ref().and_then(|reading| reading.error.clone()),
        // What the router actually reads: the normalised view, so the console
        // does not re-derive `spent`/`expires_at` from the raw windows and
        // disagree with the gateway about them.
        "summary": summary,
    }))
}

#[derive(Debug, serde::Deserialize)]
pub struct ActionInput {
    pub action_id: String,
}

/// Run one of the usage card's buttons (magpie `auth.action`).
///
/// Only a declared action runs: the id must be one the account's last reading
/// named, so a client cannot make the gateway ask the vendor for something the
/// package never offered.
pub async fn usage_action(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<ActionInput>,
) -> Result<Json<Value>, ApiError> {
    let connection = load(&state, &id)?;
    let action_id = input.action_id.trim();
    if action_id.is_empty()
        || action_id.len() > 40
        || !action_id
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
    {
        return Err(ApiError::new(400, "INVALID_ACTION_ID"));
    }
    let declared = state
        .store
        .connection_allowance(&connection.id)
        .map_err(ApiError::storage)?
        .and_then(|reading| serde_json::from_str::<Value>(&reading.windows).ok())
        .and_then(|value| value.get("actions").and_then(Value::as_array).cloned())
        .is_some_and(|actions| {
            actions
                .iter()
                .any(|action| action.get("id").and_then(Value::as_str) == Some(action_id))
        });
    if !declared {
        return Err(ApiError::new(422, "ACTION_NOT_DECLARED")
            .detail("the account's last reading does not name this action"));
    }
    run_hook(&state, &id, "action", json!({ "id": action_id })).await
}

/// Press the vendor's daily check-in once (magpie accounts checkin).
pub async fn checkin(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    run_hook(&state, &id, "checkin", json!({})).await
}

/// The package's declared provider options (auth.options).
pub async fn options(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    run_hook(&state, &id, "options", json!({})).await
}

#[derive(Debug, serde::Deserialize)]
pub struct ImportInput {
    pub texts: Vec<String>,
}

/// Turn pasted file texts into sign-ins via the package's auth.import hook.
pub async fn import_accounts(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<ImportInput>,
) -> Result<Json<Value>, ApiError> {
    run_hook(&state, &id, "import", json!({ "texts": input.texts })).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a row that names a non-default wire is written; an OpenAI-compatible
    /// row stays absent so the default path is unchanged.
    #[test]
    fn only_rows_that_declare_a_wire_are_stored() {
        let rows = vec![
            json!({ "id": "messages-model", "wire": "anthropic" }),
            json!({ "id": "chat-model" }),
        ];
        assert_eq!(
            model_wires(&rows),
            vec![("messages-model".to_owned(), "anthropic".to_owned())]
        );
    }
}
