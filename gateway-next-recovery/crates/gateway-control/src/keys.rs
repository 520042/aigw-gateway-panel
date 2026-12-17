use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use gateway_contracts::{KeyCreated, KeyEnabledInput, KeyInput};
use gateway_domain::AccessKey;

pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Vec<AccessKey>>, ApiError> {
    Ok(Json(state.store.keys().map_err(ApiError::storage)?))
}

pub async fn create(
    State(state): State<GatewayContext>,
    Json(input): Json<KeyInput>,
) -> Result<(StatusCode, Json<KeyCreated>), ApiError> {
    let label = input.label.trim();
    if label.is_empty() || label.len() > 120 {
        return Err(ApiError::new(400, "INVALID_LABEL"));
    }
    let (key, token) = state.store.create_key(label).map_err(ApiError::storage)?;
    Ok((StatusCode::CREATED, Json(KeyCreated { key, token })))
}

pub async fn rotate(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<KeyCreated>, ApiError> {
    let (key, token) = state
        .store
        .rotate_key(&id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "KEY_NOT_FOUND"))?;
    Ok(Json(KeyCreated { key, token }))
}

pub async fn enable(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
    Json(input): Json<KeyEnabledInput>,
) -> Result<Json<AccessKey>, ApiError> {
    if !state
        .store
        .set_key_enabled(&id, input.enabled)
        .map_err(ApiError::storage)?
    {
        return Err(ApiError::new(404, "KEY_NOT_FOUND"));
    }
    let key = state
        .store
        .keys()
        .map_err(ApiError::storage)?
        .into_iter()
        .find(|k| k.id == id)
        .ok_or_else(|| ApiError::new(404, "KEY_NOT_FOUND"))?;
    Ok(Json(key))
}

pub async fn delete(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    if !state.store.delete_key(&id).map_err(ApiError::storage)? {
        return Err(ApiError::new(404, "KEY_NOT_FOUND"));
    }
    Ok(StatusCode::NO_CONTENT)
}
