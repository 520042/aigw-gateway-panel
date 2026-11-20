mod adjust;
mod aggregate;
mod anthropic;
mod attribution;
mod auth;
mod chat;
mod device_flow;
pub mod error;
pub mod groups;
pub mod insights;
mod keys;
mod login;
pub mod metrics;
mod oauth;
mod pool;
pub mod probe_models;
pub mod reqlog;
mod routes;
mod sources;
pub mod subscriptions;
pub mod verification;

use axum::{
    extract::State,
    middleware,
    routing::{get, post},
    Json, Router,
};
use gateway_contracts::Health;
use gateway_credentials::Vault;
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use std::sync::Arc;

pub use error::ApiError;

#[derive(Clone)]
pub struct GatewayContext {
    pub store: Arc<Store>,
    pub vault: Arc<Vault>,
    pub relay: OpenAiRelay,
    /// Validated plugin descriptors, keyed by id. The core routes by
    /// `plugin_id` but never executes plugin code: every entry is metadata.
    pub plugins: Arc<PluginCatalog>,
    pub admin_token: Option<Arc<String>>,
    pub allowed_hosts: Arc<Vec<String>>,
    /// Whether to believe `X-Forwarded-Host` / `Forwarded` when deciding which
    /// host a request was addressed to.
    ///
    /// Off by default, and that default is the safe one: those headers are set by
    /// the client unless a proxy overwrites them, so honouring them unconditionally
    /// would let any caller claim any host and walk straight through the host
    /// allow-list. Turning it on is a statement that this gateway is reachable
    /// only through a proxy that sets them.
    pub trust_forwarded_host: bool,
    /// Process counters for the metrics endpoint.
    pub metrics: Arc<metrics::Metrics>,
    /// Per-account refresh locks so concurrent 401s drive one token request.
    pub subscription_refresh: Arc<subscriptions::RefreshSingleFlight>,
    /// In-memory pending OAuth authorizations (single-use, expiring).
    pub auth_flows: Arc<oauth::AuthFlows>,
    /// In-memory pending device-login flows for client-only upstreams.
    pub login_flows: Arc<login::LoginFlows>,
    /// Known platforms and how each one's credential is obtained. Separate from
    /// `plugins` on purpose: a plugin answers "how does this protocol work", a
    /// provider answers "which platform is this and can the gateway log in".
    pub providers: Arc<gateway_plugin_registry::providers::ProviderCatalog>,
}

pub fn router(state: GatewayContext) -> Router {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/plugins", get(plugins))
        .route("/api/v1/providers", get(providers))
        .route("/api/v1/providers/groups", get(provider_groups))
        .route("/api/v1/sources", get(sources::list).post(sources::create))
        .route(
            "/api/v1/sources/:id",
            axum::routing::put(sources::update).delete(sources::delete),
        )
        .route("/api/v1/sources/:id/sync", post(sources::sync_models))
        .route("/api/v1/sources/:id/probe", post(sources::probe_endpoint))
        .route("/api/v1/sources/:id/adjustments", get(sources::adjustments))
        .route("/api/v1/sources/:id/test", post(sources::test))
        .route(
            "/api/v1/sources/:id/subscription",
            axum::routing::put(subscriptions::link_source),
        )
        .route(
            "/api/v1/subscriptions",
            get(subscriptions::list).post(subscriptions::create),
        )
        .route(
            "/api/v1/subscriptions/:id",
            axum::routing::delete(subscriptions::delete),
        )
        .route(
            "/api/v1/subscriptions/:id/refresh",
            post(subscriptions::refresh),
        )
        // Standard authorization flows against endpoints the operator names.
        // Device authorization for upstreams that only serve their own client.
        .route("/api/v1/subscriptions/login", post(login::start))
        .route(
            "/api/v1/subscriptions/login/:id",
            get(login::poll).delete(login::cancel),
        )
        // The platform redirects the browser here. Reached by a redirect, not the
        // console, so it carries a single-use flow id instead of the admin header.
        .route(
            "/api/v1/subscriptions/login/:id/callback",
            get(login::callback),
        )
        .route("/api/v1/subscriptions/oauth/pkce", post(oauth::pkce_start))
        .route(
            "/api/v1/subscriptions/oauth/callback",
            get(oauth::oauth_callback),
        )
        .route(
            "/api/v1/subscriptions/oauth/device",
            post(oauth::device_start),
        )
        .route(
            "/api/v1/subscriptions/oauth/device/:id",
            get(oauth::device_poll),
        )
        // Preset platform connectors: endpoints fixed by the connector, so the
        // operator only names the account. The code comes back via the
        // provider's own page and is pasted in to finish.
        .route(
            "/api/v1/subscriptions/oauth/preset",
            post(oauth::preset_start),
        )
        .route(
            "/api/v1/subscriptions/oauth/preset/complete",
            post(oauth::preset_complete),
        )
        .route(
            "/api/v1/sources/:id/verification",
            get(verification::state).post(verification::enqueue),
        )
        .route(
            "/api/v1/sources/:id/verification/stop",
            post(verification::stop),
        )
        .route("/api/v1/keys", get(keys::list).post(keys::create))
        .route(
            "/api/v1/keys/:id",
            axum::routing::patch(keys::enable).delete(keys::delete),
        )
        .route("/api/v1/keys/:id/rotate", post(keys::rotate))
        .route("/api/v1/requests", get(requests))
        .route("/api/v1/insights", get(insights::insights))
        .route(
            "/api/v1/sources/probe-models",
            post(probe_models::probe_models),
        )
        .route("/api/v1/routes", get(routes::list).put(routes::save))
        .route("/api/v1/groups", get(groups::list).put(groups::save))
        .route(
            "/api/v1/groups/:name",
            axum::routing::delete(groups::delete),
        )
        .route("/api/v1/routes/:id", axum::routing::delete(routes::delete))
        .route("/api/v1/metrics", get(metrics_endpoint))
        .route("/api/v1/chat/completions", post(chat::chat))
        .route("/v1/chat/completions", post(chat::chat))
        // Anthropic Messages entry: same client authentication, translated to
        // the canonical request before any upstream is chosen.
        .route("/v1/messages", post(anthropic::messages))
        .route("/v1/models", get(sources::models))
        // Authenticate every route, then record which client key is responsible.
        // Attribution never rejects: authorization is decided by `auth::guard`.
        .route_layer(middleware::from_fn_with_state(state.clone(), auth::guard))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            attribution::attribute,
        ))
        .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024))
        .with_state(state)
}

async fn health(State(state): State<GatewayContext>) -> Result<Json<Health>, ApiError> {
    let sources = state.store.sources().map_err(ApiError::storage)?;
    let requests = state.store.requests().map_err(ApiError::storage)?;
    Ok(Json(Health {
        version: env!("CARGO_PKG_VERSION").into(),
        mode: "single_node".into(),
        database: "sqlite_wal".into(),
        encryption: state.vault.backend().into(),
        sources: sources.len(),
        enabled_sources: sources.iter().filter(|s| s.enabled).count(),
        requests: requests.len(),
        plugins: state.plugins.len(),
        skipped_plugins: state.plugins.skipped().len(),
        admin_auth_required: state.admin_token.is_some(),
        data_auth_required: true,
        limitations: vec![
            "text_chat_only".into(),
            // A preset connector for one platform now ships, but it has only been
            // exercised against a simulated provider: no real authorization has
            // been performed, so no platform is claimed as verified.
            "subscriptions_no_real_platform".into(),
            "request_history_latest_200".into(),
            // Plugin support is descriptor-only; claiming otherwise would imply
            // third-party adapters already run inside this process.
            "plugins_descriptor_only".into(),
        ],
    }))
}

/// Registered plugin descriptors plus what was skipped. Never includes
/// credentials, manifest text, or absolute host paths.
async fn plugins(
    State(state): State<GatewayContext>,
) -> Result<Json<gateway_plugin_registry::PluginList>, ApiError> {
    Ok(Json(gateway_plugin_registry::PluginList {
        plugins: state.plugins.summaries(),
        skipped: state.plugins.skipped_summaries(),
    }))
}

/// Known platforms, with their category and how a credential is obtained.
///
/// Read-only and credential-free by construction: a provider is a catalogue row,
/// not a stored secret, so this payload is safe to serve to the console.
async fn providers(
    State(state): State<GatewayContext>,
) -> Result<Json<gateway_plugin_registry::providers::ProviderList>, ApiError> {
    Ok(Json(state.providers.list()))
}

/// Per-group counts in display order, so the console renders headings from one
/// authority instead of counting in the browser and drifting from it.
async fn provider_groups(
    State(state): State<GatewayContext>,
) -> Result<Json<Vec<gateway_plugin_registry::providers::GroupCount>>, ApiError> {
    Ok(Json(state.providers.group_counts()))
}

async fn requests(
    State(state): State<GatewayContext>,
) -> Result<Json<Vec<gateway_domain::RequestRecord>>, ApiError> {
    Ok(Json(state.store.requests().map_err(ApiError::storage)?))
}

/// Prometheus text exposition. Admin-only: source and key counts are business
/// data, so this endpoint is not exposed unauthenticated like `/healthz`.
async fn metrics_endpoint(State(state): State<GatewayContext>) -> Result<String, ApiError> {
    let sources = state.store.sources().map_err(ApiError::storage)?;
    let enabled = sources.iter().filter(|source| source.enabled).count();
    Ok(metrics::render(&state.metrics, sources.len(), enabled))
}
