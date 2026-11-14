//! Explicit model routes: stable aliases pinned to one (source, model) pair.
//!
//! Same-name models on different sources are never auto-picked. An agent that
//! must survive source-id churn uses an alias; routing is always an explicit
//! administrative decision, never a random or weighted fallback.
use crate::{sources, ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use gateway_storage::ModelRoute;
use serde_json::Value;

fn valid_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 256
        && !alias.contains('@')
        && alias.chars().all(|c| !c.is_whitespace() && !c.is_control())
}

pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Vec<ModelRoute>>, ApiError> {
    Ok(Json(state.store.model_routes().map_err(ApiError::storage)?))
}

pub async fn save(
    State(state): State<GatewayContext>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<ModelRoute>), ApiError> {
    let invalid = || ApiError::new(400, "INVALID_MODEL_ROUTE");
    let object = body.as_object().ok_or_else(invalid)?;
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "alias" | "source_id" | "model"))
    {
        return Err(invalid());
    }
    let alias = object
        .get("alias")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    let source_id = object
        .get("source_id")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    let model = object
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if !valid_alias(alias) || model.is_empty() || model.len() > 256 || model.contains('@') {
        return Err(invalid());
    }
    let record = state
        .store
        .source(source_id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
    if record.source.is_demo {
        return Err(ApiError::new(400, "DEMO_READ_ONLY"));
    }
    if !record.source.enabled || !record.source.models.iter().any(|m| m == model) {
        return Err(ApiError::new(400, "INVALID_MODEL_ROUTE"));
    }
    // The bound adapter must still allow the model, or the route would point
    // at a request the gateway would refuse on the very first call.
    sources::runnable_plugin(&state, &record.source.plugin_id, 400)?;
    state
        .store
        .save_model_route(alias, source_id, model)
        .map_err(ApiError::storage)?;
    let route = ModelRoute {
        alias: alias.to_owned(),
        source_id: source_id.to_owned(),
        model: model.to_owned(),
        last_used_at: None,
    };
    Ok((StatusCode::CREATED, Json(route)))
}

pub async fn delete(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let alias = id;
    if !state
        .store
        .delete_model_route(&alias)
        .map_err(ApiError::storage)?
    {
        return Err(ApiError::new(404, "ROUTE_NOT_FOUND"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Resolve the requested model name to one concrete source record and the
/// upstream model name to send. Resolution order:
///
/// 1. explicit `model@source` — a direct model on that source;
/// 2. an explicit alias route — **authoritative for that name**: the upstream
///    model is always `route.model`, so `alias=m → source=B, model=n` sends
///    `n` even when other sources carry a model literally called `m`. A broken
///    route target fails loudly instead of silently falling back;
/// 3. an unambiguous direct model match;
/// 4. ambiguity is an error, never an automatic pick.
pub(crate) fn select_source(
    state: &GatewayContext,
    requested: &str,
) -> Result<(gateway_domain::SourceRecord, String), ApiError> {
    let (model, selected) = requested
        .split_once('@')
        .map_or((requested, None), |(m, s)| (m, Some(s)));
    let all = state.store.sources().map_err(ApiError::storage)?;
    let candidates: Vec<_> = all
        .iter()
        .filter(|s| {
            s.enabled && selected.is_none_or(|id| id == s.id) && s.models.iter().any(|m| m == model)
        })
        .cloned()
        .collect();
    if candidates.is_empty() {
        // The explicit source does not carry the model directly: allow the
        // alias, but only when the route is pinned to exactly that source.
        if let Some(route) = state.store.model_route(model).map_err(ApiError::storage)? {
            let matches_selection = selected.is_none_or(|id| id == route.source_id);
            if matches_selection {
                return resolve_route_target(state, &route);
            }
        }
        return Err(ApiError::new(404, "MODEL_NOT_FOUND"));
    }
    if candidates.len() > 1 {
        // The same model lives on several sources: only an explicit route
        // disambiguates, and it must point at one of the carrying sources.
        if let Some(route) = state.store.model_route(model).map_err(ApiError::storage)? {
            if candidates.iter().any(|s| s.id == route.source_id) {
                return resolve_route_target(state, &route);
            }
        }
        return Err(ApiError::new(409, "AMBIGUOUS_MODEL"));
    }
    // Exactly one direct candidate, but a route may also exist for this name:
    // the alias is authoritative, so its target (and health) decides.
    if let Some(route) = state.store.model_route(model).map_err(ApiError::storage)? {
        return resolve_route_target(state, &route);
    }
    let record = state
        .store
        .source(&candidates[0].id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
    Ok((record, model.to_owned()))
}

/// Turn a configured route into a concrete target, recording usage. A route
/// whose target is disabled or has lost its model must fail loudly: silently
/// rerouting a pinned alias would break the agent's stability guarantee.
fn resolve_route_target(
    state: &GatewayContext,
    route: &gateway_storage::ModelRoute,
) -> Result<(gateway_domain::SourceRecord, String), ApiError> {
    let record = state
        .store
        .source(&route.source_id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(409, "ROUTE_TARGET_UNAVAILABLE"))?;
    if !record.source.enabled || !record.source.models.iter().any(|m| m == &route.model) {
        return Err(ApiError::new(409, "ROUTE_TARGET_UNAVAILABLE"));
    }
    state
        .store
        .touch_model_route(&route.alias)
        .map_err(ApiError::storage)?;
    Ok((record, route.model.clone()))
}
