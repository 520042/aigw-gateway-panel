//! Probing a source that has not been saved yet.
//!
//! Adding a source from the catalogue used to mean retyping its model list even
//! though the address and the credential were already known — and the existing
//! probe endpoint takes a source id, so it can only answer for something that
//! already exists. This answers the question the form actually has: "what models
//! does this endpoint serve, right now, with this credential?"
//!
//! The whole point is that it does **not** persist anything. It builds an
//! in-memory `Source` from the request, runs it through the same validation the
//! save path uses, and calls the relay's model listing — which already routes
//! through the SSRF guard. A probe that accepted a private address, or a plugin
//! the save path would reject, would report success for a source that cannot be
//! created.
use crate::{sources, ApiError, GatewayContext};
use axum::{extract::State, Json};
use gateway_contracts::SourceInput;
use gateway_domain::{AuthKind, Source};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct ProbeModelsInput {
    /// Catalogue entry the form is working from. Optional: a hand-typed endpoint
    /// has none, and the address is then required instead.
    #[serde(default)]
    pub provider_id: Option<String>,
    /// Explicit address. Used when it is given, so the form reflects edits the
    /// operator made after picking a platform.
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Sent only for this call and never stored. Kept out of every log line and
    /// out of the response, mirroring the save path's write-only rule.
    #[serde(default)]
    pub secret: Option<String>,
    /// Whether to allow a private-network destination. Off unless the operator
    /// ticked it in the form, exactly like a saved source.
    #[serde(default)]
    pub allow_private: bool,
}

#[derive(Debug, Serialize)]
pub struct ProbeModelsReport {
    /// The address that was actually probed, so the form can show what it used
    /// rather than assuming it matches the input.
    pub base_url: String,
    /// Model ids the endpoint listed, sorted and de-duplicated. Empty is a valid
    /// answer: an endpoint that serves no models is not an error here, the form
    /// then keeps whatever the operator typed.
    pub models: Vec<String>,
    pub status: String,
    pub duration_ms: u64,
    /// Present only when the probe failed; a stable code, never upstream text.
    pub error_code: Option<String>,
}

fn invalid() -> ApiError {
    ApiError::new(400, "INVALID_PROBE_REQUEST")
}

pub async fn probe_models(
    State(state): State<GatewayContext>,
    Json(body): Json<Value>,
) -> Result<Json<ProbeModelsReport>, ApiError> {
    let input: ProbeModelsInput =
        serde_json::from_value(body).map_err(|_| ApiError::new(400, "INVALID_PROBE_REQUEST"))?;

    // Resolve the address: the catalogue's, unless the form sent one.
    let catalogue_url = input.provider_id.as_deref().and_then(|id| {
        state
            .providers
            .get(id)
            .map(|provider| provider.base_url.clone())
    });
    let base_url = match input
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(value) => value.trim_end_matches('/').to_owned(),
        None => catalogue_url.ok_or_else(invalid)?,
    };
    if base_url.len() > 2048 {
        return Err(invalid());
    }

    let plugin_id = match input.plugin_id.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => value.to_owned(),
        // Fall back to the catalogue's adapter, then to the passthrough default —
        // the same order the form uses when it seeds a draft.
        _ => input
            .provider_id
            .as_deref()
            .and_then(|id| state.providers.get(id))
            .map(|provider| provider.plugin_id.clone())
            .unwrap_or_else(|| "openai-compatible".to_owned()),
    };

    // The credential is optional: a keyless lane has none, and a keyed endpoint
    // still lists its models without one (it answers 401, which is reported as
    // such instead of pretending the endpoint is unreachable).
    let secret = input
        .secret
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 65536)
        .map(str::to_owned);
    let auth_kind = if secret.is_some() {
        AuthKind::Bearer
    } else {
        AuthKind::None
    };

    // Build the same shape the save path validates, so a probe cannot succeed for
    // something `create` would reject.
    let probe_input = SourceInput {
        name: "probe".to_owned(),
        base_url: base_url.clone(),
        auth_kind,
        plugin_id: Some(plugin_id.clone()),
        provider_id: input.provider_id.clone(),
        enabled: true,
        allow_private: input.allow_private,
        models: Vec::new(),
        secret: secret.clone(),
        clear_secret: false,
        verification: None,
        adjustments: None,
    };
    gateway_relay::validate_source(&probe_input)?;
    // Availability check only: a plugin this build cannot run must not be probed,
    // because the save path would refuse it and a green probe would be a lie.
    sources::runnable_plugin(&state, &plugin_id, 400)?;

    // A transient source, never persisted. The id is only used for logging paths
    // that take a source, and this call does not write a record.
    let source = Source {
        id: "probe-unsaved".to_owned(),
        name: "probe".to_owned(),
        base_url,
        auth_kind,
        plugin_id,
        provider_id: input.provider_id,
        enabled: true,
        allow_private: input.allow_private,
        is_demo: false,
        models: Vec::new(),
        has_secret: secret.is_some(),
        status: "untested".to_owned(),
        last_error: None,
        updated_at: 0,
    };
    let profile = sources::transport_profile(&state, &source)?;
    let started = std::time::Instant::now();
    let report = match state
        .relay
        .models_with_profile(&source, secret.as_deref(), &profile)
        .await
    {
        Ok(models) => {
            let mut models = models;
            models.sort();
            models.dedup();
            ProbeModelsReport {
                base_url: source.base_url.clone(),
                models,
                status: "ok".to_owned(),
                duration_ms: started.elapsed().as_millis() as u64,
                error_code: None,
            }
        }
        // A failure is not an error response: the form keeps the catalogue's
        // model list and moves on. Reporting it as 200 with a status lets the
        // page say "could not fetch automatically" without a red toast per
        // mistyped character in the address.
        Err(error) => ProbeModelsReport {
            base_url: source.base_url.clone(),
            models: Vec::new(),
            status: "failed".to_owned(),
            duration_ms: started.elapsed().as_millis() as u64,
            error_code: Some(error.code.clone()),
        },
    };
    Ok(Json(report))
}
