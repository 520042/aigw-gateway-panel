mod agent;
mod aggregate;
pub mod allowance;
pub mod allowance_outlook;
mod anthropic;
mod attribution;
mod auth;
mod chat;
mod device_flow;
pub mod error;
mod execution;
pub mod first_byte;
mod gateway_rpc;
mod github;
pub mod groups;
mod hooks;
pub mod insights;
mod jsondoc;
mod keys;
mod login;
pub mod lanes;
pub mod loopback;
mod magpie;
mod market;
mod materialize;
mod mcp;
pub mod metrics;
mod oauth;
mod packages;
mod pages;
mod plan_context;
// The page bridge is served verbatim; exported so a test can check it parses.
pub use pages::civil_from_days;
pub use pages::BRIDGE_JS;
pub mod configdoc;
pub mod middleware;
pub mod plugin_stats;
pub mod prices;
pub use packages::execution_fingerprint_for;
mod model_check;
mod package_auth;
mod plugin_tools;
mod pool;
pub mod probe_models;
pub mod provider_connections;
mod provider_host;
pub mod provider_timer;
// Tests assert against the real answer rather than a hardcoded `false`; the
// module stays private, the one fact they need is re-exported.
pub use provider_host::host_available;
pub mod otlp;
pub mod progress;
pub mod reqlog;
pub mod request_csv;
mod response_fields;
mod responses;
mod retirement;
mod routes;
pub mod routing;
mod sources;
mod strategies;
pub mod subscriptions;
pub mod verification;

use axum::{
    extract::State,
    http::header,
    middleware as axum_middleware,
    response::{IntoResponse, Response},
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
    /// The directory this gateway owns, beside its database and vault.
    ///
    /// Packages are materialised under `<data_dir>/plugins/<id>/` when they are
    /// enabled: a package with runtime dependencies needs a real `node_modules`
    /// on disk, and a tarball read per request can never provide one. `None`
    /// means "no writable home" (some tests), and then a package is extracted to
    /// a temp directory per request exactly as before.
    pub data_dir: Option<std::path::PathBuf>,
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
    pub lanes: Arc<lanes::LaneRegistry>,
    pub first_byte: Arc<first_byte::FirstByteTimeout>,
    /// Per-account refresh locks so concurrent 401s drive one token request.
    pub subscription_refresh: Arc<subscriptions::RefreshSingleFlight>,
    /// Per-account renewal backoff (30s→30min) so a dead sign-in is not re-asked
    /// on every request. In-memory; a restart forgets it, as magpie does.
    pub renew_backoff: Arc<subscriptions::RenewBackoff>,
    /// Per-connection check-in ledger: when the vendor's own day allows the next
    /// ask. A captcha or a settled day is not retried on every loop.
    pub checkin_ledger: Arc<subscriptions::CheckinLedger>,
    /// In-memory pending OAuth authorizations (single-use, expiring).
    pub auth_flows: Arc<oauth::AuthFlows>,
    /// In-memory pending device-login flows for client-only upstreams.
    pub login_flows: Arc<login::LoginFlows>,
    /// Loopback listeners bound for logins whose platform pins the redirect to
    /// `127.0.0.1`. Keyed by a flow-scoped id, since a listener cannot be cloned.
    pub loopbacks: loopback::SharedListeners,
    /// Known platforms and how each one's credential is obtained. Separate from
    /// `plugins` on purpose: a plugin answers "how does this protocol work", a
    /// provider answers "which platform is this and can the gateway log in".
    pub providers: Arc<gateway_plugin_registry::providers::ProviderCatalog>,
    /// Cached allowance readings, loaded at startup and refreshed by
    /// `allowance::allowance_loop`.
    ///
    /// In memory because the routing path reads it on every group miss: reading
    /// SQLite there would add a query per request, and running the package's
    /// `usage` hook there would add a Node process. A stale-by-minutes figure is
    /// the right trade for "which account has credits left".
    pub allowances: Arc<AllowanceCache>,
    /// Per-group cursor for the `weighted` strategy.
    ///
    /// In memory on purpose: the cursor only decides where a round continues, so
    /// a restart starting from the first member is correct behaviour, not a loss.
    /// Persisting it would need a write on every request for no observable gain.
    pub routing_cursors: Arc<std::sync::Mutex<std::collections::HashMap<String, u64>>>,
    /// Live request progress: who is running, what just finished. Published by
    /// `Journal::started`/`finished`, consumed by the `/api/v1/requests/stream`
    /// SSE endpoint. In memory only — a restart has nothing to replay.
    pub progress: Arc<progress::ProgressHub>,
    /// OTLP/HTTP exporter for finished requests. `None` when
    /// `GATEWAY_OTLP_ENDPOINT` is not set: no exporter, no background task, no
    /// timers — the gateway behaves exactly as before.
    pub otlp: Option<otlp::OtlpExporter>,
}

impl GatewayContext {
    /// Take the next turn of a group's weighted round.
    pub fn routing_cursor(&self, group: &str) -> u64 {
        let mut cursors = match self.routing_cursors.lock() {
            Ok(cursors) => cursors,
            Err(poisoned) => poisoned.into_inner(),
        };
        let cursor = cursors.entry(group.to_owned()).or_insert(0);
        let value = *cursor;
        *cursor = cursor.wrapping_add(1);
        value
    }
}

/// In-process cache of the last allowance reading per connection.
///
/// A plain mutex over a small map: the map changes only when a background
/// refresh lands, and the critical section is a hash lookup.
#[derive(Default)]
pub struct AllowanceCache {
    entries: std::sync::Mutex<std::collections::HashMap<String, allowance::Allowance>>,
}

impl AllowanceCache {
    pub fn get(&self, connection_id: &str) -> Option<allowance::Allowance> {
        self.entries
            .lock()
            .ok()
            .and_then(|map| map.get(connection_id).cloned())
    }

    pub fn put(&self, connection_id: &str, reading: allowance::Allowance) {
        if let Ok(mut map) = self.entries.lock() {
            map.insert(connection_id.to_owned(), reading);
        }
    }

    pub fn forget(&self, connection_id: &str) {
        if let Ok(mut map) = self.entries.lock() {
            map.remove(connection_id);
        }
    }

    /// Every reading, for the console's list view.
    pub fn snapshot(&self) -> std::collections::HashMap<String, allowance::Allowance> {
        self.entries
            .lock()
            .map(|map| map.clone())
            .unwrap_or_default()
    }
}

pub fn router(state: GatewayContext) -> Router {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/plugins", get(plugins))
        .route("/api/v1/market", get(market::list))
        .route("/api/v1/market/refresh", post(market::refresh))
        // Prices are imported on demand, never fetched by the gateway on its own.
        .route("/api/v1/market/prices", get(prices::summary))
        .route(
            "/api/v1/market/prices/refresh",
            post(prices::refresh_handler),
        )
        .route(
            "/api/v1/market/mirror",
            get(market::mirror).post(market::update_mirror),
        )
        .route("/api/v1/market/stats", get(market::stats))
        .route("/api/v1/market/tagged", get(market::tagged))
        .route("/api/v1/market/panels", get(pages::panels))
        .route("/api/v1/market/actions", get(pages::actions))
        .route("/api/v1/market/packages", get(packages::list))
        .route("/api/v1/market/packages/latest", get(packages::latest))
        .route("/api/v1/market/packages/install", post(packages::install))
        .route("/api/v1/market/packages/updates", post(packages::updates))
        .route(
            "/api/v1/market/packages/:id",
            get(packages::detail).delete(packages::remove),
        )
        .route(
            "/api/v1/market/packages/:id/options",
            get(packages::options).put(packages::save_options),
        )
        .route("/api/v1/market/packages/:id/enable", post(packages::enable))
        .route(
            "/api/v1/market/packages/:id/disable",
            post(packages::disable),
        )
        .route(
            "/api/v1/market/packages/:id/rollback",
            post(packages::rollback),
        )
        .route(
            "/api/v1/market/packages/:id/describe",
            post(provider_host::describe),
        )
        // A community page package: opening it mints a token the frame carries,
        // because an iframe cannot send the admin header. The frame's own routes
        // are not under `/api/`, so the admin guard leaves them alone; the token
        // is what authorises them.
        .route("/api/v1/market/packages/:id/page/open", post(pages::open))
        // Agent packages: preview lists the exact keys and files, apply writes
        // them after confirm + the previewed key-set hash, restore puts them back.
        .route(
            "/api/v1/market/packages/:id/agent/preview",
            post(agent::preview),
        )
        .route(
            "/api/v1/market/packages/:id/agent/apply",
            post(agent::apply),
        )
        .route(
            "/api/v1/market/packages/:id/agent/restore",
            post(agent::restore),
        )
        .route("/pkg-page/:id/:token/_magpie/bridge.js", get(pages::bridge))
        .route(
            "/pkg-page/:id/:token/options",
            get(pages::page_options).put(pages::save_page_options),
        )
        .route("/pkg-page/:id/:token/read", post(pages::read))
        .route("/pkg-page/:id/:token/*path", get(pages::file))
        .route(
            "/api/v1/market/packages/:id/source",
            post(retirement::legacy_retired),
        )
        .route(
            "/api/v1/market/packages/:id/models",
            post(provider_host::models),
        )
        .route(
            "/api/v1/market/packages/:id/login",
            post(package_auth::start),
        )
        .route(
            "/api/v1/market/packages/:id/account",
            post(package_auth::account),
        )
        .route(
            "/api/v1/market/packages/logins/:login_id",
            get(package_auth::poll),
        )
        .route(
            "/api/v1/market/packages/logins/:login_id/cancel",
            post(package_auth::cancel),
        )
        .route(
            "/api/v1/market/packages/logins/:login_id/code",
            post(package_auth::submit_code),
        )
        .route("/api/v1/providers", get(providers))
        .route("/api/v1/providers/groups", get(provider_groups))
        .route(
            "/api/v1/provider-connections",
            get(provider_connections::list).post(provider_connections::create),
        )
        .route(
            "/api/v1/provider-connections/summary",
            get(provider_connections::summary),
        )
        .route(
            "/api/v1/provider-connections/:id",
            get(provider_connections::get)
                .patch(provider_connections::update)
                .delete(provider_connections::delete),
        )
        .route(
            "/api/v1/provider-connections/:id/models",
            get(provider_connections::models),
        )
        .route(
            "/api/v1/provider-connections/:id/model-check",
            post(model_check::check),
        )
        .route(
            "/api/v1/provider-connections/:id/sync",
            post(provider_connections::sync),
        )
        .route(
            "/api/v1/provider-connections/:id/usage",
            get(provider_connections::usage),
        )
        .route(
            "/api/v1/provider-connections/:id/usage/refresh",
            post(provider_connections::refresh_usage),
        )
        .route(
            "/api/v1/provider-connections/:id/usage/action",
            post(provider_connections::usage_action),
        )
        .route(
            "/api/v1/provider-connections/:id/checkin",
            post(provider_connections::checkin),
        )
        .route(
            "/api/v1/provider-connections/:id/options",
            get(provider_connections::options),
        )
        .route(
            "/api/v1/provider-connections/:id/import",
            post(provider_connections::import_accounts),
        )
        .route(
            "/api/v1/mcp/tools",
            get(plugin_tools::list).post(plugin_tools::call),
        )
        .route("/api/v1/search/vendors", get(plugin_tools::search_vendors))
        .route("/api/v1/search/ask", post(plugin_tools::search_ask))
        // G6: the legacy source management surface is read-only history. Every
        // route answers 410 with a stable code; no handler below can create,
        // re-enable, sync, probe or verify an old source.
        .route("/api/v1/retirement/preview", get(retirement::preview))
        .route(
            "/api/v1/sources",
            get(retirement::legacy_retired).post(retirement::legacy_retired),
        )
        .route(
            "/api/v1/sources/:id",
            axum::routing::put(retirement::legacy_retired).delete(retirement::legacy_retired),
        )
        .route("/api/v1/sources/:id/sync", post(retirement::legacy_retired))
        .route(
            "/api/v1/sources/:id/catalogue",
            get(retirement::legacy_retired),
        )
        .route(
            "/api/v1/sources/:id/probe",
            post(retirement::legacy_retired),
        )
        .route(
            "/api/v1/sources/:id/adjustments",
            get(retirement::legacy_retired),
        )
        .route("/api/v1/sources/:id/test", post(retirement::legacy_retired))
        .route(
            "/api/v1/sources/:id/subscription",
            axum::routing::put(retirement::legacy_retired),
        )
        .route(
            "/api/v1/sources/:id/accounts",
            get(retirement::legacy_retired),
        )
        .route(
            "/api/v1/subscriptions",
            get(subscriptions::list).post(subscriptions::create),
        )
        .route("/api/v1/subscriptions/import", post(subscriptions::import))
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
        // Two ways into the same completion path:
        //
        //   GET  — the platform redirects the browser here. Reached by a redirect, not
        //          by the console, so it carries a single-use flow id instead of the
        //          admin header, exactly like the OAuth callback.
        //   POST — the operator's browser may not be on the gateway's machine (server
        //          deployment, phone, container), so the redirect lands on *their*
        //          loopback and never reaches this process. Pasting the callback URL
        //          back is the documented way out of that, and it is a console call so
        //          it does carry the admin header.
        .route(
            "/api/v1/subscriptions/login/:id/callback",
            get(login::callback).post(login::submit_callback),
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
            get(retirement::legacy_retired).post(retirement::legacy_retired),
        )
        .route(
            "/api/v1/sources/:id/verification/stop",
            post(retirement::legacy_retired),
        )
        .route("/api/v1/keys", get(keys::list).post(keys::create))
        .route(
            "/api/v1/keys/:id",
            axum::routing::patch(keys::enable).delete(keys::delete),
        )
        .route("/api/v1/keys/:id/rotate", post(keys::rotate))
        .route("/api/v1/requests", get(requests))
        .route("/api/v1/requests/export.csv", get(requests_export_csv))
        .route("/api/v1/requests/stream", get(request_stream))
        .route("/api/v1/otlp", get(otlp::status))
        .route("/api/v1/otlp/test", post(otlp::test))
        .route("/api/v1/requests/:id/attempts", get(request_attempts))
        .route("/api/v1/requests/:id/skips", get(request_skips))
        .route("/api/v1/insights", get(insights::insights))
        .route("/api/v1/allowances", get(allowance_outlook::outlook))
        .route(
            "/api/v1/sources/probe-models",
            post(retirement::legacy_retired),
        )
        .route("/api/v1/routes", get(routes::list).put(routes::save))
        .route("/api/v1/groups", get(groups::list).put(groups::save))
        .route(
            "/api/v1/groups/found",
            get(groups::found).post(groups::set_found),
        )
        .route("/api/v1/groups/order", axum::routing::post(groups::order))
        .route("/api/v1/groups/import", axum::routing::post(groups::import))
        .route(
            "/api/v1/groups/found/:name/switch",
            axum::routing::post(groups::switch_found),
        )
        .route("/api/v1/groups/:name/share", get(groups::share))
        .route(
            "/api/v1/groups/:name/copy",
            axum::routing::post(groups::copy),
        )
        .route("/api/v1/model-catalogue", get(groups::catalogue))
        .route("/api/v1/groups/:name/plan", get(groups::plan))
        // Switching a group off, or moving it in the list, is a property of the
        // group itself rather than of its members: a members-only save must not
        // reset either.
        .route(
            "/api/v1/groups/:name/switch",
            axum::routing::post(groups::switch),
        )
        // What a group's strategy may name: the built-ins plus every strategy an
        // enabled gateway package declares.
        .route("/api/v1/strategies", get(strategies::list))
        .route(
            "/api/v1/groups/:name",
            axum::routing::delete(groups::delete),
        )
        .route("/api/v1/routes/:id", axum::routing::delete(routes::delete))
        .route("/api/v1/metrics", get(metrics_endpoint))
        .route("/api/v1/chat/completions", post(chat::chat))
        .route("/v1/chat/completions", post(chat::chat))
        // OpenAI Responses entry: text and function tools, streamed and not.
        // Same client key as the other client entries.
        .route("/v1/responses", post(responses::create))
        // Anthropic Messages entry: same client authentication, translated to
        // the canonical request before any upstream is chosen.
        .route("/v1/messages", post(anthropic::messages))
        .route("/v1/models", get(sources::models))
        // What a caller may pin with X-Magpie-Account (magpie's own list shape).
        .route("/v1/magpie/accounts", get(magpie::accounts))
        // MCP server for local agents: Streamable HTTP, JSON-RPC over POST.
        // Authenticated by the same client key as the other client entries.
        .route("/mcp", post(mcp::endpoint))
        // Magpie's own address for the same server. An MCP configuration copied
        // from its docs works verbatim instead of 404-ing on the path.
        .route("/mcp/magpie/tools", post(mcp::endpoint))
        // Authenticate every route, then record which client key is responsible.
        // Attribution never rejects: authorization is decided by `auth::guard`.
        .route_layer(axum_middleware::from_fn_with_state(
            state.clone(),
            auth::guard,
        ))
        .route_layer(axum_middleware::from_fn_with_state(
            state.clone(),
            attribution::attribute,
        ))
        .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024))
        .with_state(state)
}

async fn health(State(state): State<GatewayContext>) -> Result<Json<Health>, ApiError> {
    let connections = state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?;
    let requests = state.store.requests().map_err(ApiError::storage)?;
    Ok(Json(Health {
        version: env!("CARGO_PKG_VERSION").into(),
        mode: "single_node".into(),
        database: "sqlite_wal".into(),
        encryption: state.vault.backend().into(),
        connections: connections.len(),
        enabled_connections: connections.iter().filter(|c| c.enabled).count(),
        legacy_sources_retired: true,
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
            // Plugin *hooks* run in an isolated child process, so the old
            // `plugins_descriptor_only` claim is no longer true and was removed.
            // What is still out of scope is stated instead of implied. A package
            // page (sandboxed frame, bridge, optional local service) does work,
            // so `plugin_page_and_agent_not_rendered` was split: only the agent
            // runtime remains unimplemented.
            "plugin_agent_runtime_not_executed".into(),
            // Plugin strategies run now, so the old "not executed" claim was
            // false. What remains true is the cost: one isolated process per
            // decision, which is not magpie's in-process 20 ms.
            "plugin_strategies_out_of_process".into(),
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

/// The same rows the Activity page reads, as a downloadable spreadsheet.
///
/// A `Content-Disposition: attachment` response rather than a JSON envelope:
/// the browser's own download UI is what keeps a 20k-row export out of memory
/// in a React state and what shows the file size while it streams.
async fn requests_export_csv(
    State(state): State<GatewayContext>,
) -> Result<Response, ApiError> {
    let records = state.store.requests_all().map_err(ApiError::storage)?;
    let body = request_csv::render(&records);
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"requests.csv\"",
            ),
        ],
        body,
    )
        .into_response())
}

/// Live request progress over Server-Sent Events: one `update` event per
/// change, each carrying the whole snapshot (running requests, the last
/// completed ones, process counters). Snapshots rather than deltas so a
/// reconnect or a slow reader cannot drift; a comment heartbeat every 15s keeps
/// middleboxes from closing the connection while the gateway is idle.
///
/// The admin token is checked by the `/api/` middleware before this handler
/// runs. A browser cannot attach a header to `EventSource`, so the console
/// reads this with `fetch` + a stream reader instead of `EventSource`.
async fn request_stream(
    State(state): State<GatewayContext>,
) -> Result<Response, ApiError> {
    use futures_util::StreamExt;
    // Process counters live on `Metrics`, not on the hub, so every frame is
    // stamped with the readings as of that frame. Broadcast frames from the
    // hub carry zero here; stamping them at the edge keeps one number in one
    // place and stops the console's "total / failed" line from resetting the
    // moment a request starts.
    fn stamp(
        state: &GatewayContext,
        mut snapshot: progress::ProgressSnapshot,
    ) -> progress::ProgressSnapshot {
        snapshot.requests_total = state
            .metrics
            .requests_total
            .load(std::sync::atomic::Ordering::Relaxed);
        snapshot.requests_failed = state
            .metrics
            .requests_failed
            .load(std::sync::atomic::Ordering::Relaxed);
        snapshot.requests_cancelled = state
            .metrics
            .requests_cancelled
            .load(std::sync::atomic::Ordering::Relaxed);
        snapshot
    }
    let (first, updates) = state
        .progress
        .subscribe((0, 0, 0));
    let first = stamp(&state, first);
    let first_event = format!(
        "event: update\ndata: {}\n\n",
        serde_json::to_string(&first).unwrap_or_else(|_| "{}".into())
    );
    // The first frame is the snapshot as of connecting; then every change.
    // `BroadcastStream` turns a lag into an error item; the snapshot is
    // self-contained, so on a lag we re-read the live state rather than
    // disconnect a slow console.
    let updates_state = state.clone();
    let counter_stream = tokio_stream::wrappers::BroadcastStream::new(updates).map(
        move |item| {
            let snapshot = match item {
                Ok(snapshot) => snapshot,
                Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(_)) => {
                    updates_state.progress.snapshot((0, 0, 0))
                }
            };
            let snapshot = stamp(&updates_state, snapshot);
            Ok::<_, std::convert::Infallible>(axum::body::Bytes::from(format!(
                "event: update\ndata: {}\n\n",
                serde_json::to_string(&snapshot).unwrap_or_else(|_| "{}".into())
            )))
        },
    );
    let heartbeat = tokio_stream::wrappers::IntervalStream::new({
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
        interval.tick().await; // the first tick is immediate; drop it
        interval
    })
    .map(|_| Ok::<_, std::convert::Infallible>(axum::body::Bytes::from_static(b": heartbeat\n\n")));
    let body = futures_util::stream::once(async move {
        Ok::<_, std::convert::Infallible>(axum::body::Bytes::from(first_event))
    })
    .chain(tokio_stream::StreamExt::merge(counter_stream, heartbeat));
    Ok((
        [
            (header::CONTENT_TYPE, "text/event-stream; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
            (
                header::HeaderName::from_static("x-accel-buffering"),
                "no",
            ),
        ],
        axum::body::Body::from_stream(body),
    )
        .into_response())
}

/// Candidates skipped before an outbound attempt (for example, a cooling
/// account). Kept apart from attempts so "2 attempts" never means one call plus
/// one account that was never contacted.
async fn request_skips(
    State(state): State<GatewayContext>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<gateway_domain::RequestSkip>>, ApiError> {
    Ok(Json(
        state.store.request_skips(&id).map_err(ApiError::storage)?,
    ))
}

/// Attempts for one request. An older request has no rows; the console must say
/// "not recorded" instead of inventing them from the current configuration.
async fn request_attempts(
    State(state): State<GatewayContext>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<gateway_domain::RequestAttempt>>, ApiError> {
    Ok(Json(
        state
            .store
            .request_attempts(&id)
            .map_err(ApiError::storage)?,
    ))
}

/// Prometheus text exposition. Admin-only: source and key counts are business
/// data, so this endpoint is not exposed unauthenticated like `/healthz`.
async fn metrics_endpoint(State(state): State<GatewayContext>) -> Result<String, ApiError> {
    let connections = state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?;
    let enabled = connections.iter().filter(|c| c.enabled).count();
    Ok(metrics::render_with_lanes(
        &state.metrics,
        &state.lanes,
        connections.len(),
        enabled,
    ))
}
