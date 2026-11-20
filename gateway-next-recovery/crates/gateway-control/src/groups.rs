//! Managing route groups: a name clients call, backed by ordered targets.
use crate::{sources, ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// Same character rule as an alias: a group name is a model name to the client,
/// so it must survive being used as one.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && !name.contains('@')
        && name.chars().all(|c| !c.is_whitespace() && !c.is_control())
}

pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let groups = state.store.route_groups().map_err(ApiError::storage)?;
    let payload: Vec<Value> = groups
        .into_iter()
        .map(|group| {
            serde_json::json!({
                "name": group.name,
                "description": group.description,
                "members": group.members.into_iter().map(|(source_id, model)| {
                    serde_json::json!({ "source_id": source_id, "model": model })
                }).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(Json(Value::Array(payload)))
}

pub async fn save(
    State(state): State<GatewayContext>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let invalid = || ApiError::new(400, "INVALID_ROUTE_GROUP");
    let object = body.as_object().ok_or_else(invalid)?;
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "name" | "description" | "members"))
    {
        return Err(invalid());
    }
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if !valid_name(name) {
        return Err(invalid());
    }
    let description = object
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let members_value = object
        .get("members")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    if members_value.len() > MAX_GROUP_MEMBERS {
        return Err(invalid());
    }
    let mut members: Vec<(String, String)> = Vec::with_capacity(members_value.len());
    for entry in members_value {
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
        members.push((source_id.to_owned(), model.to_owned()));
    }

    // A name that shadows an alias or a real model would silently capture calls
    // meant for something else. Refused here rather than resolved by precedence,
    // because precedence changes behaviour without telling anyone.
    let is_new = !state
        .store
        .route_group_exists(name)
        .map_err(ApiError::storage)?;
    if is_new {
        let conflicts = state
            .store
            .route_name_conflicts(name)
            .map_err(ApiError::storage)?;
        if !conflicts.is_empty() {
            return Err(ApiError::new(400, "GROUP_NAME_CONFLICT"));
        }
    }

    // Every member must be callable right now, or the group advertises a target
    // that fails the moment it is reached.
    for (source_id, model) in &members {
        let record = state
            .store
            .source(source_id)
            .map_err(ApiError::storage)?
            .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?;
        if record.source.is_demo {
            return Err(ApiError::new(400, "DEMO_READ_ONLY"));
        }
        if !record.source.enabled || !record.source.models.iter().any(|m| m == model) {
            return Err(ApiError::new(400, "INVALID_ROUTE_GROUP"));
        }
        sources::runnable_plugin(&state, &record.source.plugin_id, 400)?;
    }

    state
        .store
        .save_route_group(name, description, &members, now_ms())
        .map_err(ApiError::storage)?;
    let saved = state
        .store
        .route_group_members(name)
        .map_err(ApiError::storage)?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "name": name,
            "description": description,
            "members": saved.into_iter().map(|(source_id, model)| {
                serde_json::json!({ "source_id": source_id, "model": model })
            }).collect::<Vec<_>>(),
        })),
    ))
}

pub async fn delete(
    State(state): State<GatewayContext>,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    let removed = state
        .store
        .delete_route_group(&name)
        .map_err(ApiError::storage)?;
    if !removed {
        return Err(ApiError::new(404, "GROUP_NOT_FOUND"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// A cap that keeps one client call from becoming an unbounded series of upstream
/// attempts. Same reasoning as `MAX_ROUTE_TARGETS`.
pub const MAX_GROUP_MEMBERS: usize = 16;
