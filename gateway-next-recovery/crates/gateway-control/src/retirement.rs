//! G6 retirement surface.
//!
//! Legacy sources are kept read-only as backup/audit data. Their management API
//! answers 410 so no caller can create, re-enable, sync or verify one; the only
//! legacy read left is the credential-free summary below, which the console uses
//! to explain what is being retained. Routing and the model catalogue read
//! Provider connections exclusively.

use crate::{ApiError, GatewayContext};
use axum::{extract::State, Json};
use gateway_storage::retirement::RetirementPreview;

pub const LEGACY_SOURCES_RETIRED: &str = "LEGACY_SOURCES_RETIRED";
pub const LEGACY_SOURCE_TARGET_RETIRED: &str = "LEGACY_SOURCE_TARGET_RETIRED";

/// Every `/api/v1/sources*` route. 410 rather than 404: the endpoint existed and
/// was deliberately withdrawn, so an old client gets a stable reason it can log
/// instead of silently treating a typo as "not found".
pub async fn legacy_retired() -> ApiError {
    ApiError::new(410, LEGACY_SOURCES_RETIRED).detail(
        "Legacy sources are retired read-only. Create a Provider connection and bind its credential instead.",
    )
}

/// A route, group or explicit target that names an old `src_...` id. Fail closed:
/// silently rerouting it would resurrect a destination the operator was told was
/// retired.
pub(crate) fn legacy_target_error() -> ApiError {
    ApiError::new(410, LEGACY_SOURCE_TARGET_RETIRED).detail(
        "This target is a retired legacy source. Point it at a Provider connection (pc_...) first.",
    )
}

pub async fn preview(
    State(state): State<GatewayContext>,
) -> Result<Json<RetirementPreview>, ApiError> {
    state
        .store
        .retirement_preview()
        .map(Json)
        .map_err(ApiError::storage)
}
