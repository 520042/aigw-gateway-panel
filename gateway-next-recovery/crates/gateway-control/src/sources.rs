use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use gateway_contracts::{SourceInput, TestInput};
use gateway_domain::{new_id, now_ms, AuthKind, Source, SourceRecord, VerificationSettings};
use serde_json::{json, Value};

pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Vec<Source>>, ApiError> {
    Ok(Json(state.store.sources().map_err(ApiError::storage)?))
}

pub async fn create(
    State(state): State<GatewayContext>,
    Json(input): Json<SourceInput>,
) -> Result<(StatusCode, Json<Source>), ApiError> {
    let saved = save(&state, new_id("src_"), input, None)?;
    Ok((StatusCode::CREATED, Json(saved)))
}

pub async fn update(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<SourceInput>,
) -> Result<Json<Source>, ApiError> {
    let old = state
        .store
        .source(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
    if old.source.is_demo {
        return Err(ApiError::new(400, "DEMO_READ_ONLY"));
    }
    Ok(Json(save(&state, id, input, Some(old))?))
}

fn save(
    state: &GatewayContext,
    id: String,
    mut input: SourceInput,
    old: Option<SourceRecord>,
) -> Result<Source, ApiError> {
    input.name = input.name.trim().into();
    input.base_url = input.base_url.trim().trim_end_matches('/').into();
    input.models = input
        .models
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    input.models.sort();
    input.models.dedup();
    if input.name.is_empty()
        || input.name.len() > 120
        || input.models.len() > 1000
        || input
            .models
            .iter()
            .any(|s| s.len() > 256 || s.contains('@'))
        || input.secret.as_ref().is_some_and(|s| s.len() > 65536)
    {
        return Err(ApiError::new(400, "INVALID_SOURCE"));
    }
    let plugin_id = resolve_plugin(state, &input, old.as_ref())?;
    let descriptor = runnable_plugin(state, &plugin_id, 400)?;
    if input
        .models
        .iter()
        .any(|model| !descriptor.model_policy.allows(model))
    {
        return Err(ApiError::new(400, "PLUGIN_MODEL_NOT_ALLOWED"));
    }
    gateway_relay::validate_source(&input)?;
    let changed_plugin = old
        .as_ref()
        .is_some_and(|r| r.source.plugin_id != plugin_id);
    let changed_destination = old
        .as_ref()
        .is_some_and(|r| r.source.base_url != input.base_url);
    let secret = input.secret.as_deref().filter(|s| !s.is_empty());
    // A source backed by a subscription account has no local secret by design:
    // the credential lives in the account and travels at call time. Requiring
    // re-entry would make linked sources uneditable.
    let subscription_backed = old
        .as_ref()
        .map(|record| {
            state
                .store
                .subscription_for_source(&record.source.id)
                .map(|link| link.is_some())
                .unwrap_or(false)
        })
        .unwrap_or(false);
    // Never move an existing credential to a new host merely by editing a URL.
    if ((changed_plugin && old.as_ref().is_some_and(|r| r.encrypted_secret.is_some()))
        || (changed_destination && input.auth_kind == AuthKind::Bearer && !subscription_backed))
        && secret.is_none()
        && !input.clear_secret
    {
        return Err(ApiError::new(400, "SECRET_REENTRY_REQUIRED"));
    }
    let encrypted = if input.clear_secret || input.auth_kind == AuthKind::None {
        None
    } else if let Some(secret) = secret {
        Some(state.vault.encrypt(secret, &id).map_err(ApiError::vault)?)
    } else {
        old.as_ref().and_then(|r| r.encrypted_secret.clone())
    };
    // A plugin that declares its secret as required needs one at save time unless the
    // source is (or is about to be) backed by a subscription account. The narrowing is
    // deliberate: a newly created source has no account bound yet, so this only opens
    // the door when the caller names a catalogue platform that has a login flow —
    // which is exactly the source the console will bind an account to. A hand-typed
    // endpoint names no platform and keeps the strict rule.
    let will_bind_account = input
        .provider_id
        .as_deref()
        .and_then(|provider_id| state.providers.get(provider_id))
        .is_some_and(|provider| provider.login_params.is_some());
    let secret_expectation = encrypted.is_some() || subscription_backed || will_bind_account;
    validate_bound_values(descriptor, &input.base_url, secret_expectation)?;
    if input.auth_kind == AuthKind::Bearer && encrypted.is_none() && !secret_expectation {
        return Err(ApiError::new(400, "SECRET_REQUIRED"));
    }
    let old_settings = state
        .store
        .verification_settings(&id)
        .map_err(ApiError::storage)?;
    let was_enabled = old_settings.enabled;
    let previous_models = old.as_ref().map(|record| record.source.models.clone());
    let next_settings = input.verification.clone();
    if let Some(settings) = &next_settings {
        validate_verification_settings(settings, &input.models)?;
    }
    // Health is evidence about connectivity, so only a change that can affect
    // connectivity invalidates it. Editing the display name (or any other
    // purely cosmetic field) used to reset a real "verified" result to
    // "untested" — losing the one piece of operational evidence the operator
    // had, for a change that cannot possibly have affected the upstream.
    // These are exactly the columns the DB revision trigger watches.
    let connection_unchanged = old.as_ref().is_some_and(|previous| {
        let previous = &previous.source;
        previous.base_url == input.base_url
            && previous.auth_kind == input.auth_kind
            && previous.enabled == input.enabled
            && previous.allow_private == input.allow_private
            && previous.models == input.models
            && previous.plugin_id == plugin_id
            && previous.has_secret == encrypted.is_some()
    });
    let (status, last_error) = match old.as_ref() {
        Some(previous) if connection_unchanged => (
            previous.source.status.clone(),
            previous.source.last_error.clone(),
        ),
        _ => ("untested".to_owned(), None),
    };
    // Per-source request adjustments are validated before anything is written,
    // so a rule that could never work is rejected while the operator is looking
    // at the form. Persisting them happens after the source row exists: the
    // table has a foreign key to `sources`.
    if let Some(raw) = input.adjustments.as_ref() {
        let rules: Vec<crate::adjust::Rule> = raw
            .iter()
            .map(|value| {
                serde_json::from_value(value.clone())
                    .map_err(|_| ApiError::new(400, "INVALID_ADJUSTMENT"))
            })
            .collect::<Result<_, _>>()?;
        crate::adjust::validate(&rules).map_err(|code| ApiError::new(400, code))?;
    }
    let source = Source {
        id,
        name: input.name,
        base_url: input.base_url,
        auth_kind: input.auth_kind,
        plugin_id,
        // Recorded when the source came from a catalogue entry. Not derived from
        // the address: matching on base_url would attribute a hand-typed source
        // to a platform its operator never picked.
        provider_id: input.provider_id,
        enabled: input.enabled,
        allow_private: input.allow_private,
        is_demo: false,
        models: input.models,
        has_secret: encrypted.is_some(),
        status,
        last_error,
        updated_at: now_ms(),
    };
    let saved = if let Some(expected) = old {
        state
            .store
            .save_source_with_verification_if_current(
                &expected,
                source,
                encrypted,
                next_settings.as_ref(),
            )
            .map_err(ApiError::storage)?
            .ok_or_else(|| ApiError::new(409, "SOURCE_CHANGED"))?
    } else {
        state
            .store
            .save_source_with_verification(source, encrypted, next_settings.as_ref())
            .map_err(ApiError::storage)?
    };
    // The source row exists now, so the foreign key on `source_adjustments`
    // can be satisfied. Omitting the field preserves the existing rules; an
    // empty array clears them.
    if let Some(raw) = input.adjustments.as_ref() {
        state
            .store
            .set_source_adjustments(&saved.id, &serde_json::Value::Array(raw.clone()))
            .map_err(ApiError::storage)?;
    }
    let newly_selected = previous_models
        .as_ref()
        .is_some_and(|previous| saved.models.iter().any(|model| !previous.contains(model)));
    if previous_models.is_none()
        || newly_selected
        || (!was_enabled
            && next_settings
                .as_ref()
                .is_some_and(|settings| settings.enabled))
    {
        enqueue_automatic(state, &saved, "source_saved")?;
    }
    Ok(saved)
}

fn validate_verification_settings(
    settings: &VerificationSettings,
    models: &[String],
) -> Result<(), ApiError> {
    let selected: std::collections::HashSet<_> = settings.models.iter().collect();
    if selected.len() > 20
        || selected.len() != settings.models.len()
        || settings.models.iter().any(|m| !models.contains(m))
        || (settings.enabled && selected.is_empty())
    {
        return Err(ApiError::new(400, "INVALID_VERIFICATION_SELECTION"));
    }
    Ok(())
}

/// Resolves the adapter a source is bound to.
///
/// An omitted `plugin_id` keeps whatever the source already used, or the
/// built-in adapter for a new source. A named plugin must be registered: the
/// gateway never falls back to a different adapter, because silently routing a
/// source through an adapter it did not ask for is how a credential ends up at
/// the wrong upstream.
fn resolve_plugin(
    state: &GatewayContext,
    input: &SourceInput,
    old: Option<&SourceRecord>,
) -> Result<String, ApiError> {
    let requested = input
        .plugin_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| old.map(|record| record.source.plugin_id.clone()))
        .unwrap_or_else(|| gateway_plugin_registry::default_plugin_id().to_owned());
    if !state.plugins.contains(&requested) {
        return Err(ApiError::new(400, "PLUGIN_NOT_AVAILABLE"));
    }
    Ok(requested)
}

pub(crate) fn runnable_plugin<'a>(
    state: &'a GatewayContext,
    plugin_id: &str,
    status: u16,
) -> Result<&'a gateway_plugin_api::PluginDescriptor, ApiError> {
    let Some(descriptor) = state.plugins.get(plugin_id).map(|p| &p.descriptor) else {
        // Count it here so the metric reflects real rejections rather than
        // requiring a separate instrumentation point at every call site.
        state.metrics.record_rejection("PLUGIN_NOT_AVAILABLE");
        return Err(ApiError::new(status, "PLUGIN_NOT_AVAILABLE"));
    };
    if let Some(reason) = descriptor.unavailable_reason() {
        state.metrics.record_rejection(reason);
        return Err(ApiError::new(status, reason));
    }
    Ok(descriptor)
}

/// Validate the host-bound values a plugin declares as required.
///
/// `has_secret` is what the *call site* can prove. Saving a new source may proceed
/// without one because a subscription account can be bound afterwards; a chat call
/// may not, because by then the absence is real. The distinction lives in the caller
/// so this function stays a statement about the schema.
fn validate_bound_values(
    descriptor: &gateway_plugin_api::PluginDescriptor,
    base_url: &str,
    has_secret: bool,
) -> Result<(), ApiError> {
    use gateway_plugin_api::FieldBinding;
    let (auth, source) = descriptor.effective_schemas();
    for field in auth
        .fields
        .iter()
        .chain(&source.fields)
        .filter(|field| field.required)
    {
        match field.binding {
            Some(FieldBinding::BaseUrl) if base_url.trim().is_empty() => {
                return Err(ApiError::new(400, "BASE_URL_REQUIRED"))
            }
            Some(FieldBinding::Secret) if !has_secret => {
                return Err(ApiError::new(400, "SECRET_REQUIRED"))
            }
            // allow_private is a strongly typed bool in both input and storage:
            // false is a present value, not a missing required field.
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn validate_chat(
    state: &GatewayContext,
    source: &Source,
    request: &gateway_domain::CanonicalRequest,
) -> Result<(), ApiError> {
    let descriptor = runnable_plugin(state, &source.plugin_id, 503)?;
    if !descriptor.model_policy.allows(&request.model) {
        return Err(ApiError::new(400, "PLUGIN_MODEL_NOT_ALLOWED"));
    }
    let uses_tools = request.tools.is_some()
        || request.tool_choice.is_some()
        || request.messages.iter().any(|message| {
            message.role == "tool" || message.tool_calls.is_some() || message.tool_call_id.is_some()
        });
    if (request.stream && !descriptor.capabilities.streaming)
        || (uses_tools && !descriptor.capabilities.tool_calling)
    {
        return Err(ApiError::new(400, "PLUGIN_CAPABILITY_UNSUPPORTED"));
    }
    // A source backed by a subscription account has no stored secret by design: the
    // credential lives in the account and is fetched per call. Treating "no stored
    // secret" as "no credential" made every such source unusable for chat.
    let backed = state
        .store
        .subscription_for_source(&source.id)
        .ok()
        .flatten()
        .is_some();
    validate_bound_values(descriptor, &source.base_url, source.has_secret || backed)
}

fn enqueue_automatic(
    state: &GatewayContext,
    saved: &Source,
    trigger: &str,
) -> Result<(), ApiError> {
    let id = &saved.id;
    let settings = state
        .store
        .verification_settings(id)
        .map_err(ApiError::storage)?;
    let snapshot = state
        .store
        .probe_source(id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
    if serde_json::to_value(&snapshot.record.source).ok() != serde_json::to_value(saved).ok() {
        return Ok(()); // A later edit must not inherit this event's permission to probe.
    }
    if settings.enabled && snapshot.record.source.enabled && !snapshot.record.source.is_demo {
        state
            .store
            .enqueue_verification(id, snapshot.revision, &settings.models, trigger, true)
            .map_err(|_| ApiError::new(409, "VERIFICATION_NOT_QUEUED"))?;
    }
    Ok(())
}

/// Probe one endpoint without spending chat quota.
///
/// Asks the upstream for its model list. That exercises DNS, TLS, reachability
/// and the configured path while costing no completion tokens. Network
/// reachability, credential acceptance and model-list capability are reported
/// separately, and the result deliberately does not judge any model — use the
/// per-model verification for that. Neither does a working `/models` prove the
/// chat path or its credential: it only proves what it exercised.
pub async fn probe_endpoint(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<gateway_contracts::EndpointProbeReport>, ApiError> {
    let record = state
        .store
        .source(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
    let source = record.source.clone();
    if !source.enabled {
        return Err(ApiError::new(409, "SOURCE_DISABLED"));
    }
    let profile = transport_profile(&state, &source)?;
    // Pin the revision this probe was asked about, then resolve the credential
    // against it. A management action re-reading the live binding would let a
    // probe report on a different account than the one it started against, and a
    // source reconfigured mid-probe would answer for a configuration nobody asked
    // about. `resolve_credential` did exactly that.
    let revision = state
        .store
        .probe_source(&source.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?
        .revision;
    let secret = crate::subscriptions::bound_credential(&state, &source.id, revision).await?;
    let started = std::time::Instant::now();
    let (auth, models_endpoint, reachable, status, error_code, model_count) = match state
        .relay
        .models_with_profile(&source, secret.secret.as_deref(), &profile)
        .await
    {
        Ok(models) => (
            "ok",
            "ok",
            true,
            // Reachable + accepted credential + working model list. This is
            // deliberately not "verified": chat itself is unproven.
            "reachable",
            None,
            models.len() as u32,
        ),
        Err(error) => {
            // Network reachability, credential validity and model-list health
            // are distinct facts; report which one actually failed, never echo
            // upstream text. A 404 is a path problem, not an unreachable host.
            // DNS and address-policy failures happen before any HTTP exchange,
            // so they count as unreachable exactly like a refused connection.
            // Anything that arrives after response headers — an HTTP 408/504
            // (`upstream_response_timeout`) or a body-level timeout
            // (`upstream_body_timeout`) — proves the upstream answered and must
            // therefore NOT be reported as an unreachable network.
            let network_failed = matches!(
                error.code.as_str(),
                "upstream_connection_failed"
                    | "upstream_timeout"
                    | "upstream_transport_error"
                    | "source_dns_failed"
                    | "source_dns_timeout"
                    | "source_address_blocked"
            );
            let (auth, models_endpoint, status) = if network_failed {
                ("unproven", "untested", "unreachable")
            } else {
                match error.code.as_str() {
                    "upstream_authentication_failed" => ("rejected", "untested", "auth_error"),
                    "upstream_request_rejected" if error.status == 404 => {
                        ("unproven", "missing", "path_error")
                    }
                    _ => ("unproven", "error", "error"),
                }
            };
            (
                auth,
                models_endpoint,
                !network_failed,
                status,
                Some(error.code),
                0,
            )
        }
    };
    let duration_ms = started.elapsed().as_millis() as u64;
    // A health write that lost a race or failed storage must not be reported
    // as a successful save.
    let status_applied = state
        .store
        .set_source_status_if_current(&record, status, error_code.as_deref())
        .unwrap_or(false);
    Ok(Json(gateway_contracts::EndpointProbeReport {
        reachable,
        auth: auth.into(),
        models_endpoint: models_endpoint.into(),
        model_count,
        duration_ms,
        error_code,
        status_applied,
    }))
}

pub async fn delete(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if !state.store.delete_source(&id).map_err(ApiError::storage)? {
        return Err(ApiError::new(404, "SOURCE_NOT_FOUND"));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub fn secret(state: &GatewayContext, record: &SourceRecord) -> Result<Option<String>, ApiError> {
    record
        .encrypted_secret
        .as_ref()
        .map(|encrypted| {
            state
                .vault
                .decrypt(encrypted, &record.source.id)
                .map_err(ApiError::vault)
        })
        .transpose()
}

/// The transport profile of the plugin a source is bound to.
///
/// An unregistered plugin is an error, never a silent default: a source has no
/// defined upstream behaviour without the adapter it was bound to.
pub fn transport_profile(
    state: &GatewayContext,
    source: &Source,
) -> Result<gateway_relay::TransportProfile, ApiError> {
    let descriptor = runnable_plugin(state, &source.plugin_id, 503)?;
    // Same rule as `validate_chat`: the credential may live in a bound subscription
    // account rather than in the source record.
    let backed = state
        .store
        .subscription_for_source(&source.id)
        .ok()
        .flatten()
        .is_some();
    validate_bound_values(descriptor, &source.base_url, source.has_secret || backed)?;
    let profile = state
        .plugins
        .transport_profile(&source.plugin_id)
        .ok_or_else(|| ApiError::new(503, "PLUGIN_NOT_AVAILABLE"))?;
    // Parse the signing recipe here rather than passing JSON to the transport.
    // A scheme that cannot be computed must stop the request before it is sent:
    // the upstream would answer 401, which is indistinguishable from an expired
    // credential and much harder to diagnose.
    let signing = match profile.signing.as_ref() {
        None => None,
        Some(value) => {
            let scheme: gateway_relay::signing::SigningScheme =
                serde_json::from_value(value.clone())
                    .map_err(|_| ApiError::new(500, "INVALID_PLUGIN_PROFILE"))?;
            scheme
                .validate()
                .map_err(|_| ApiError::new(500, "INVALID_PLUGIN_PROFILE"))?;
            Some(scheme)
        }
    };
    Ok(gateway_relay::TransportProfile {
        chat_path: profile.chat_path,
        models_path: profile.models_path,
        auth: match profile.auth {
            gateway_plugin_registry::RelayAuth::Bearer => gateway_relay::AuthPlacement::Bearer,
            gateway_plugin_registry::RelayAuth::Header(name) => {
                gateway_relay::AuthPlacement::Header(name)
            }
            gateway_plugin_registry::RelayAuth::Cookie => gateway_relay::AuthPlacement::Cookie,
            gateway_plugin_registry::RelayAuth::Basic => gateway_relay::AuthPlacement::Basic,
            gateway_plugin_registry::RelayAuth::None => gateway_relay::AuthPlacement::None,
        },
        adapter: profile.adapter,
        auto_approve_remote_actions: profile.auto_approve_remote_actions,
        fixed_headers: profile.fixed_headers,
        api_version_header: profile.api_version_header,
        api_version: profile.api_version,
        signing,
        request_fields: gateway_relay::RequestFieldMap {
            model: profile.request_fields.model,
            messages: profile.request_fields.messages,
            stream: profile.request_fields.stream,
            max_tokens: profile.request_fields.max_tokens,
            temperature: profile.request_fields.temperature,
            tools: profile.request_fields.tools,
            tool_choice: profile.request_fields.tool_choice,
            fixed: profile.request_fields.fixed,
        },
    })
}

pub async fn sync_models(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<Source>, ApiError> {
    let record = state
        .store
        .source(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
    if !record.source.enabled {
        return Err(ApiError::new(409, "SOURCE_DISABLED"));
    }
    let profile = transport_profile(&state, &record.source)?;
    let descriptor = runnable_plugin(&state, &record.source.plugin_id, 503)?;
    // Same reason as the probe: resolve against the revision this sync started
    // against, and use the account a real call would use.
    let revision = state
        .store
        .probe_source(&record.source.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?
        .revision;
    let secret =
        crate::subscriptions::bound_credential(&state, &record.source.id, revision).await?;
    let mut models = state
        .relay
        .models_with_profile(&record.source, secret.secret.as_deref(), &profile)
        .await?;
    models.sort();
    models.dedup();
    if models.iter().any(|model| {
        model.trim() != model || model.is_empty() || model.len() > 256 || model.contains('@')
    }) {
        return Err(ApiError::new(502, "INVALID_MODEL_ID"));
    }
    models.retain(|model| descriptor.model_policy.allows(model));
    // Apply only to the unchanged snapshot; never resurrect or overwrite a newer source.
    let saved = state
        .store
        .update_models_with_verification_if_current(&record, models)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(409, "SOURCE_CHANGED"))?;
    enqueue_automatic(&state, &saved, "models_synced")?;
    Ok(Json(saved))
}

pub async fn test(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<TestInput>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        crate::verification::test_model(state, id, input.model).await?,
    ))
}

/// The per-source request adjustments currently stored.
///
/// Read separately from `Source` because they are configuration the operator
/// edits, not a property of the row: folding them into the source DTO would make
/// every source response carry a rule list nobody asked for. `SourceInput` still
/// accepts them on write, so this is the read half of the same field.
pub async fn adjustments(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if state
        .store
        .source(&id)
        .map_err(ApiError::storage)?
        .is_none()
    {
        return Err(ApiError::new(404, "SOURCE_NOT_FOUND"));
    }
    let rules = crate::adjust::rules_for(&state, &id);
    Ok(Json(json!({ "adjustments": rules })))
}

pub async fn models(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let sources = state.store.sources().map_err(ApiError::storage)?;
    let mut data = Vec::new();
    // A model is only advertised when calling it would actually work. The same
    // three checks therefore guard both branches below: an alias pointing at a
    // source whose plugin disappeared must not be listed either, because an
    // agent that discovers it here would receive a 503 and read that as an
    // upstream outage rather than a routing problem.
    let advertises = |source: &gateway_domain::Source, model: &str| {
        if !source.enabled {
            return false;
        }
        // The model must be one this source actually serves. `model_policy`
        // describes what the *adapter* permits, not what the operator
        // configured: with `allow_custom` a policy accepts any name, so checking
        // it alone would advertise an alias whose target model was removed.
        if !source.models.iter().any(|candidate| candidate == model) {
            return false;
        }
        let Ok(descriptor) = runnable_plugin(&state, &source.plugin_id, 503) else {
            return false;
        };
        if validate_bound_values(descriptor, &source.base_url, source.has_secret).is_err() {
            return false;
        }
        descriptor.model_policy.allows(model)
    };
    for source in &sources {
        for model in source
            .models
            .iter()
            .filter(|model| advertises(source, model))
        {
            data.push(
                json!({"id":format!("{model}@{}", source.id),"object":"model",
                "created":source.updated_at/1000,"owned_by":source.id}),
            );
        }
    }
    // Explicit aliases are callable model names; advertise them alongside the
    // per-source routes so an agent can discover the stable names.
    //
    // An alias may share its name with a real model on some source. Both would
    // then be advertised under the same `id`, and a client reading the catalog
    // could not tell which one a call would reach — worse, `id` is the field a
    // client keys on, so a duplicate is simply ambiguous. The alias wins, since
    // it is the name the operator deliberately made stable; the colliding
    // per-source entry is dropped. Calling `model@source` explicitly still
    // reaches the underlying model.
    let mut aliases = Vec::new();
    for route in state.store.model_routes().map_err(ApiError::storage)? {
        let Some(source) = sources.iter().find(|source| source.id == route.source_id) else {
            continue;
        };
        if !advertises(source, &route.model) {
            continue;
        }
        aliases.push((
            route.alias.clone(),
            source.updated_at / 1000,
            route.source_id.clone(),
        ));
    }
    // Per-source entries are always `model@source`, so they can never collide
    // with an alias (aliases may not contain `@`). No de-duplication is needed
    // there; the explicit form stays addressable even when an alias shadows the
    // bare name.
    for (alias, created, source_id) in aliases {
        data.push(json!({"id": alias, "object": "model",
            "created": created, "owned_by": source_id}));
    }
    Ok(Json(json!({"object":"list","data":data})))
}
