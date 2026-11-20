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

/// One alias as the console reads it: its chain, in the order it will be tried.
///
/// The stored row only knows the primary target; the remaining entries live in a
/// separate table. Returning the chain here is what lets the editor show and
/// reorder what `resolve_route_target` will actually do, instead of showing the
/// first target and silently dropping the rest.
#[derive(serde::Serialize)]
pub struct RouteView {
    pub alias: String,
    pub source_id: String,
    pub model: String,
    pub last_used_at: Option<u64>,
    /// Always at least one entry; `[0]` repeats `source_id`/`model`.
    pub targets: Vec<RouteTargetView>,
}

#[derive(serde::Serialize)]
pub struct RouteTargetView {
    pub source_id: String,
    pub model: String,
}

pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Vec<RouteView>>, ApiError> {
    let routes = state.store.model_routes().map_err(ApiError::storage)?;
    // One query for every fallback, rather than one per alias.
    let mut extras = state
        .store
        .model_route_extra_targets()
        .map_err(ApiError::storage)?;
    let mut views = Vec::with_capacity(routes.len());
    for route in routes {
        let mut targets = vec![RouteTargetView {
            source_id: route.source_id.clone(),
            model: route.model.clone(),
        }];
        for (source_id, model) in extras.remove(&route.alias).unwrap_or_default() {
            targets.push(RouteTargetView { source_id, model });
        }
        views.push(RouteView {
            alias: route.alias,
            source_id: route.source_id,
            model: route.model,
            last_used_at: route.last_used_at,
            targets,
        });
    }
    Ok(Json(views))
}

pub async fn save(
    State(state): State<GatewayContext>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<ModelRoute>), ApiError> {
    let invalid = || ApiError::new(400, "INVALID_MODEL_ROUTE");
    let object = body.as_object().ok_or_else(invalid)?;
    // Two shapes:
    //   {alias, source_id, model}                  single target (unchanged)
    //   {alias, targets: [{source_id, model}, …]}   ordered chain
    //
    // The chain form exists so an alias can keep working when its first target
    // is rate limited. It is strictly opt-in: without `targets` the alias stays
    // pinned to exactly one destination.
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "alias" | "source_id" | "model" | "targets"))
    {
        return Err(invalid());
    }
    let alias = object
        .get("alias")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if !valid_alias(alias) {
        return Err(invalid());
    }
    let mut targets: Vec<(String, String)> = Vec::new();
    if let Some(list) = object.get("targets") {
        let list = list.as_array().ok_or_else(invalid)?;
        if list.is_empty() || list.len() > MAX_ROUTE_TARGETS {
            return Err(invalid());
        }
        for entry in list {
            let entry = entry.as_object().ok_or_else(invalid)?;
            if entry
                .keys()
                .any(|key| !matches!(key.as_str(), "source_id" | "model"))
            {
                return Err(invalid());
            }
            let source_id = entry
                .get("source_id")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            let model = entry
                .get("model")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            if model.is_empty() || model.len() > 256 || model.contains('@') {
                return Err(invalid());
            }
            targets.push((source_id.to_owned(), model.to_owned()));
        }
        // The same destination twice in one chain would make the second entry
        // unreachable and the chain's length misleading.
        let mut seen = std::collections::HashSet::new();
        if targets
            .iter()
            .any(|(source_id, model)| !seen.insert((source_id.clone(), model.clone())))
        {
            return Err(invalid());
        }
    } else {
        let source_id = object
            .get("source_id")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let model = object
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        if model.is_empty() || model.len() > 256 || model.contains('@') {
            return Err(invalid());
        }
        targets.push((source_id.to_owned(), model.to_owned()));
    }
    // Every target must be callable right now, or the chain would advertise a
    // fallback that fails the moment it is reached.
    for (source_id, model) in &targets {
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
    }
    state
        .store
        .save_model_route_chain(alias, &targets)
        .map_err(ApiError::storage)?;
    let (source_id, model) = &targets[0];
    let route = ModelRoute {
        alias: alias.to_owned(),
        source_id: source_id.clone(),
        model: model.clone(),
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
/// upstream model name to send.
///
/// Order, in precedence:
///
/// 1. **explicit `model@source`** — the caller named the destination, so it
///    always wins. The alias for that name is never consulted: an explicit
///    source must not be silently re-routed elsewhere. If that source lacks the
///    model (directly or via a route pinned to it), the call fails.
/// 2. **an alias route for the bare name** — authoritative: the upstream model
///    is always `route.model`, so `alias=m → source=B, model=n` sends `n` even
///    when other sources carry a model literally called `m`. This is what makes
///    an alias stable, and it also resolves the ambiguous-name case instead of
///    reporting `AMBIGUOUS_MODEL` for a name the operator has pinned.
/// 3. **an unambiguous direct match** on exactly one enabled source.
/// 4. otherwise: `MODEL_NOT_FOUND`, or `AMBIGUOUS_MODEL` when several sources
///    carry the name and no route pins it.
pub(crate) fn select_source(
    state: &GatewayContext,
    requested: &str,
) -> Result<(gateway_domain::SourceRecord, String), ApiError> {
    // ---- 1. explicit destination -----------------------------------------
    if let Some((model, source_id)) = requested.split_once('@') {
        let record = state
            .store
            .source(source_id)
            .map_err(ApiError::storage)?
            .ok_or_else(|| ApiError::new(404, "MODEL_NOT_FOUND"))?;
        if !record.source.enabled {
            return Err(ApiError::new(404, "MODEL_NOT_FOUND"));
        }
        if record.source.models.iter().any(|m| m == model) {
            return Ok((record, model.to_owned()));
        }
        // The name may still be an alias pinned to this very source.
        if let Some(route) = state.store.model_route(model).map_err(ApiError::storage)? {
            if route.source_id == source_id {
                return resolve_route_target(state, &route);
            }
        }
        return Err(ApiError::new(404, "MODEL_NOT_FOUND"));
    }

    // ---- 2. alias route for the bare name --------------------------------
    if let Some(route) = state
        .store
        .model_route(requested)
        .map_err(ApiError::storage)?
    {
        return resolve_route_target(state, &route);
    }

    // ---- 2b. route group ------------------------------------------------
    // Placed after the alias check and before the direct match on purpose. A real
    // model name must win over a group of the same name, otherwise adding a
    // model could silently capture traffic that used to reach a group — or the
    // reverse. The save path also refuses a name that collides, so this ordering
    // is a second line of defence rather than the only one.
    if let Some(group) = resolve_group(state, requested)? {
        return Ok(group);
    }

    // ---- 3./4. direct match, or ambiguity without a pin ------------------
    let candidates: Vec<_> = state
        .store
        .sources()
        .map_err(ApiError::storage)?
        .into_iter()
        .filter(|s| s.enabled && s.models.iter().any(|m| m == requested))
        .collect();
    match candidates.len() {
        0 => Err(ApiError::new(404, "MODEL_NOT_FOUND")),
        1 => {
            let record = state
                .store
                .source(&candidates[0].id)
                .map_err(ApiError::storage)?
                .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
            Ok((record, requested.to_owned()))
        }
        _ => Err(ApiError::new(409, "AMBIGUOUS_MODEL")),
    }
}

/// Turn a configured route into a concrete target, recording usage. A route
/// whose target is disabled or has lost its model must fail loudly: silently
/// rerouting a pinned alias would break the agent's stability guarantee.
/// How many fallback targets one alias may carry. A cap keeps a single client
/// call from turning into an unbounded series of upstream attempts.
pub const MAX_ROUTE_TARGETS: usize = 8;

/// Resolve a group name to its first available member.
///
/// Returns `Ok(None)` when the name is not a group at all, so the caller can fall
/// through to the direct match. An existing but empty group is an error, not a
/// miss: the operator created it and expects calls to reach it, so silently
/// treating `auto` as "some model called auto" would hide the real problem.
fn resolve_group(
    state: &GatewayContext,
    name: &str,
) -> Result<Option<(gateway_domain::SourceRecord, String)>, ApiError> {
    let members = state
        .store
        .route_group_members(name)
        .map_err(ApiError::storage)?;
    if !state
        .store
        .route_group_exists(name)
        .map_err(ApiError::storage)?
    {
        return Ok(None);
    }
    if members.is_empty() {
        return Err(ApiError::new(409, "GROUP_EMPTY"));
    }
    let mut unavailable = 0usize;
    for (source_id, model) in members {
        match state.store.source(&source_id).map_err(ApiError::storage)? {
            // Same availability rule as an alias chain: enabled and still serving
            // the model. A runtime rate limit is deliberately *not* part of this —
            // the pool and the retry path own transient failures, and letting them
            // move a group would change routing on a blip.
            Some(record)
                if record.source.enabled && record.source.models.iter().any(|m| m == &model) =>
            {
                return Ok(Some((record, model)));
            }
            _ => unavailable += 1,
        }
    }
    // Every member is gone or disabled. Reporting the count keeps the operator from
    // hunting: "7 members, none usable" is a different fix from "the group is
    // empty".
    eprintln!(
        "route_group_unavailable group={name:?} members={}",
        unavailable
    );
    Err(ApiError::new(409, "GROUP_UNAVAILABLE"))
}

/// Resolve an alias to its first *available* target.
///
/// The primary target is tried first. If it is unavailable — disabled, or it
/// lost the model — the chain's remaining entries are tried in order. This is
/// only about *availability*, not about runtime failures: a target that is
/// configured but currently rate limited is still returned, because the pool
/// and the retry path already handle that. Keeping the two concerns apart means
/// a chain never silently changes destination for a transient reason.
fn resolve_route_target(
    state: &GatewayContext,
    route: &gateway_storage::ModelRoute,
) -> Result<(gateway_domain::SourceRecord, String), ApiError> {
    let chain = state
        .store
        .model_route_chain(&route.alias)
        .map_err(ApiError::storage)?;
    // A route read outside `model_route_chain` (or a chain deleted concurrently)
    // still resolves through its own row.
    let chain = if chain.is_empty() {
        vec![route.clone()]
    } else {
        chain
    };
    let mut last_error = None;
    for target in &chain {
        match state
            .store
            .source(&target.source_id)
            .map_err(ApiError::storage)?
        {
            Some(record)
                if record.source.enabled
                    && record.source.models.iter().any(|m| m == &target.model) =>
            {
                state
                    .store
                    .touch_model_route(&route.alias)
                    .map_err(ApiError::storage)?;
                return Ok((record, target.model.clone()));
            }
            _ => last_error = Some(ApiError::new(409, "ROUTE_TARGET_UNAVAILABLE")),
        }
    }
    Err(last_error.unwrap_or_else(|| ApiError::new(409, "ROUTE_TARGET_UNAVAILABLE")))
}
