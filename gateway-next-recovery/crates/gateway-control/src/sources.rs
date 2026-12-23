use crate::{ApiError, GatewayContext};
use axum::{extract::State, Json};
use gateway_domain::{Source, SourceRecord};
use serde_json::{json, Value};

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
    // A Provider connection resolves its credential before this call and marks
    // the transport Source as having one. A legacy source pool is not consulted:
    // G6 retired it, and a connection without a token must fail closed here.
    validate_bound_values(descriptor, &source.base_url, source.has_secret)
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

/// Map the plugin contract's catalogue shape onto the transport's copy.
///
/// The two enums exist because the relay must not depend on the plugin crates; the
/// names differ because each crate names the shape after what it means there
/// (`ModelsArray` is `data.models[]` for a manifest author, `WorkBuddyModels` is
/// the one platform that first needed it in transport). This function is the single
/// place the mapping is written, so the two cannot drift apart silently.
fn relay_catalog_shape(
    shape: gateway_plugin_api::ModelCatalogShape,
) -> gateway_relay::adapters::CatalogShape {
    use gateway_plugin_api::ModelCatalogShape as Plugin;
    use gateway_relay::adapters::CatalogShape as Relay;
    match shape {
        Plugin::OpenAiData => Relay::OpenAiData,
        Plugin::ModelsArray => Relay::WorkBuddyModels,
        Plugin::DataArray => Relay::EnterpriseArray,
        Plugin::Categories => Relay::RaccoonCatalog,
        Plugin::ChatDisplayName => Relay::QoderChat,
    }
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
        models_shape: relay_catalog_shape(profile.models_shape),
        models_identity_host: None,
        models_tolerant: profile.models_tolerant,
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
        // Host policy, not manifest policy. The descriptor's field is refused at
        // load time when true; hardcoding false here is the second line of
        // defence so a descriptor constructed past validation still cannot make
        // the gateway approve a remote agent's actions.
        auto_approve_remote_actions: false,
        // Set per member by the control plane; a manifest cannot carry a tier.
        service_tier: None,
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

pub async fn models(
    State(state): State<GatewayContext>,
    request: axum::extract::Request,
) -> Result<Json<Value>, ApiError> {
    // A group bound to gateway keys is invisible to the other keys: the model
    // list is where an agent discovers it, so filtering here keeps a barred key
    // from trying a name it may not call.
    let key_id = request
        .extensions()
        .get::<crate::attribution::ClientIdentity>()
        .map(|identity| identity.key_id.clone());
    let mut data = Vec::new();
    // G6: the catalogue is built exclusively from Provider connections. A model
    // is advertised only when calling it would work: the connection is enabled,
    // approves chat + models, holds a credential (or is the anonymous lane), and
    // its last-good catalogue contains the name.
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        let approved = |capability: &str| {
            connection
                .capabilities
                .iter()
                .any(|value| value == capability)
        };
        if !connection.enabled
            || !approved("chat")
            || !approved("models")
            || !crate::routes::connection_has_credential(&state, &connection)
            || !crate::routes::package_is_routable(&state, &connection)?
        {
            continue;
        }
        for model in state
            .store
            .provider_connection_models(&connection.id)
            .unwrap_or_default()
        {
            data.push(json!({
                "id": format!("{}@{}", model.model, connection.id),
                "object": "model",
                "created": connection.updated_at / 1000,
                "owned_by": connection.id,
            }));
        }
    }
    // Explicit aliases are callable model names; advertise them alongside the
    // per-connection routes so an agent can discover the stable names.
    //
    // An alias is advertised only when at least one target in its chain is a
    // live connection. A chain that still names a retired `src_...` target is
    // not advertised at all: the resolver would answer 410, and listing a name
    // that cannot be called turns a deliberate retirement into a client outage.
    // An alias may share its name with a real model. The alias wins, since it is
    // the name the operator deliberately made stable; the per-connection entry
    // is always `model@pc_...`, so the two ids cannot collide.
    let mut aliases = Vec::new();
    for route in state.store.model_routes().map_err(ApiError::storage)? {
        let chain = state
            .store
            .model_route_chain(&route.alias)
            .map_err(ApiError::storage)?;
        let chain = if chain.is_empty() {
            vec![route.clone()]
        } else {
            chain
        };
        if chain
            .iter()
            .any(|target| !target.source_id.starts_with("pc_"))
        {
            continue;
        }
        let mut advertised = None;
        for target in &chain {
            if let Some(connection) =
                crate::routes::available_connection(&state, &target.source_id, &target.model)?
            {
                advertised = Some(connection);
                break;
            }
        }
        if let Some(connection) = advertised {
            aliases.push((route.alias, connection.updated_at / 1000, connection.id));
        }
    }
    for (alias, created, connection_id) in aliases {
        data.push(json!({"id": alias, "object": "model",
            "created": created, "owned_by": connection_id}));
    }
    // A route group is callable by its name; advertise the canonical
    // `group/<name>` form so an agent can discover it. The bare name keeps
    // working for clients that already call it, but listing both would show the
    // same name twice in a model menu.
    for group in state.store.route_groups().map_err(ApiError::storage)? {
        // The empty system group is a placeholder, not a callable model; a group
        // switched off is not offered either, since a call to it is refused.
        if !group.enabled {
            continue;
        }
        // A group bound to keys is not offered to a key that may not call it.
        if !group.keys.is_empty() {
            if let Some(key_id) = key_id.as_deref() {
                if !group.keys.iter().any(|allowed| allowed == key_id) {
                    continue;
                }
            }
        }
        // The advertised question is what a call can reach, not what the group
        // lists directly: a group may hold only patterns or only nested groups,
        // and reading the raw member rows would hide those from every agent.
        let shape = crate::groups::stored_group_shape(&state, &group.name)?;
        let callable = shape.members.iter().any(|(source_id, model, _)| {
            crate::routes::available_connection(&state, source_id, model)
                .map(|connection| connection.is_some())
                .unwrap_or(false)
        });
        if callable {
            data.push(json!({
                "id": format!("group/{}", group.name),
                "object": "model",
                "created": 0,
                "owned_by": "gateway",
            }));
        }
    }
    // Groups the gateway found itself: the same model on two or more providers.
    // They are computed, not stored, and only advertised while the switch is on.
    for group in crate::groups::found_groups_view(&state)? {
        if let Some(name) = group["name"].as_str() {
            data.push(json!({
                "id": format!("group/{name}"),
                "object": "model",
                "created": 0,
                "owned_by": "gateway",
            }));
        }
    }
    Ok(Json(json!({"object":"list","data":data})))
}
