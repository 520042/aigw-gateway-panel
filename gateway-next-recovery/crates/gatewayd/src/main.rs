mod mock;
mod run_lock;
mod web;
use axum::{routing::get, Json, Router};
use clap::Parser;
use gateway_control::GatewayContext;
use gateway_credentials::Vault;
use gateway_domain::{now_ms, ProviderConnection, ProviderConnectionModel};
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::json;
use std::{
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::Arc,
};

#[derive(Parser)]
// `--version` lets an operator (and the release packager) confirm which build
// is actually deployed without starting the gateway.
#[command(version, about = "gateway-next personal AI aggregation relay")]
struct Args {
    #[arg(long, default_value = "127.0.0.1")]
    host: IpAddr,
    #[arg(long, default_value_t = 8830)]
    port: u16,
    #[arg(long, default_value = "data", env = "GATEWAY_DATA_DIR")]
    data_dir: PathBuf,
    #[arg(long, default_value = "secrets/master.key", env = "GATEWAY_KEY_FILE")]
    key_file: PathBuf,
    #[arg(long, env = "GATEWAY_ADMIN_TOKEN", hide_env_values = true)]
    admin_token: Option<String>,
    /// Extra HTTP host names accepted behind a trusted TLS reverse proxy.
    #[arg(long, value_delimiter = ',')]
    allow_host: Vec<String>,
    /// Directory scanned for `<name>/plugin.toml` adapter manifests. Only
    /// descriptors are read: no plugin code is loaded or executed.
    #[arg(long, env = "GATEWAY_PLUGIN_DIR")]
    plugin_dir: Option<PathBuf>,
    /// Believe `X-Forwarded-Host` / `Forwarded` when checking the request's host.
    ///
    /// Enable only when this gateway is reachable solely through a proxy that
    /// overwrites those headers (a tunnel, a load balancer). Without a trusted
    /// proxy in front, any client can set them and bypass the host allow-list.
    #[arg(long, env = "GATEWAY_TRUST_PROXY")]
    trust_proxy: bool,
    /// Directory scanned for `<name>/provider.toml` platform entries. Catalogue
    /// metadata only: no credential and no executable code is read.
    #[arg(long, env = "GATEWAY_PROVIDER_DIR")]
    provider_dir: Option<PathBuf>,
    /// Start an ephemeral loopback mock and seed a clearly labeled demo connection.
    #[arg(long)]
    demo: bool,
    /// Run only the deterministic mock upstream, on the selected loopback port.
    #[arg(long)]
    mock_only: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    if args.mock_only {
        anyhow::ensure!(args.host.is_loopback(), "mock must bind loopback");
        let listener = tokio::net::TcpListener::bind(SocketAddr::new(args.host, args.port)).await?;
        println!("mock http://{}", listener.local_addr()?);
        axum::serve(listener, mock::router())
            .with_graceful_shutdown(shutdown())
            .await?;
        return Ok(());
    }
    anyhow::ensure!(
        args.admin_token
            .as_ref()
            .is_some_and(|token| token.len() >= 24),
        "GATEWAY_ADMIN_TOKEN is required and must be at least 24 characters"
    );
    if let Some(token) = &args.admin_token {
        anyhow::ensure!(
            token.len() >= 24,
            "admin token needs at least 24 characters"
        );
    }
    std::fs::create_dir_all(&args.data_dir)?;
    // One gateway owns a data directory at a time: two processes with different
    // plugin catalogs must not keep invalidating each other's verification state.
    let run_lock = run_lock::RunLock::acquire(&args.data_dir)
        .map_err(|error| anyhow::anyhow!("data directory is already in use: {error}"))?;
    eprintln!("data_lock path={}", run_lock.path().display());
    let store = Arc::new(Store::open(&args.data_dir.join("gateway.sqlite"))?);
    let vault = Arc::new(Vault::open(&args.key_file)?);
    let mut mock_task = None;
    if args.demo {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        mock_task = Some(tokio::spawn(async move {
            let _ = axum::serve(listener, mock::router()).await;
        }));
        // G6: demo mode uses the same routing path as every other connection.
        // It creates no legacy source row, so `--demo` cannot resurrect the old
        // stack after the switch.
        let demo_base_url = format!("http://{address}/v1");
        if store.provider_connection("pc_demo_local")?.is_none() {
            let now = now_ms();
            store.create_provider_connection(
                &ProviderConnection {
                    id: "pc_demo_local".into(),
                    provider_id: "demo-local".into(),
                    display_name: "Local mock / 本地演示".into(),
                    site: None,
                    implementation_kind: "first_party".into(),
                    implementation_id: Some("openai-compatible".into()),
                    package_name: None,
                    package_version: None,
                    package_sha256: None,
                    execution_fingerprint: None,
                    base_url: Some(demo_base_url.clone()),
                    allow_private: true,
                    auth_kind: "none".into(),
                    credential_ref: None,
                    capabilities: vec!["chat".into(), "stream".into(), "models".into()],
                    enabled: true,
                    status: "ready".into(),
                    last_error: None,
                    revision: 1,
                    created_at: now,
                    updated_at: now,
                    checkin_enabled: true,
                },
                None,
            )?;
        } else {
            // The mock binds a new ephemeral port every start. A connection
            // seeded by an earlier demo run would still point at the dead port
            // and every call would fail with upstream_connection_failed, so
            // re-point the existing row at this run's listener.
            store.update_provider_connection(
                "pc_demo_local",
                &[],
                false,
                None,
                Some(&demo_base_url),
                true,
                "ready",
                now_ms(),
            )?;
        }
        store.replace_provider_connection_models(
            "pc_demo_local",
            &[ProviderConnectionModel {
                model: "demo-chat".into(),
                display_name: None,
                owned_by: Some("demo-local".into()),
                context_window: None,
                max_output_tokens: None,
                modalities: vec!["text".into()],
                reasoning: false,
                free: true,
                rate: 0.0,
                cost: None,
                status: "available".into(),
                fetched_at: Some(now_ms()),
                first_seen_at: now_ms(),
                last_seen_at: now_ms(),
            }],
        )?;
    }
    // A configured plugin directory that cannot be read is fatal: starting with
    // a silently empty catalog would strand every source bound to a plugin.
    let plugins = match args.plugin_dir.as_deref() {
        Some(directory) => gateway_plugin_registry::load_manifest_dir_lenient(directory)
            .map_err(|_| anyhow::anyhow!("plugin directory could not be read"))?,
        None => gateway_plugin_registry::PluginCatalog::with_builtins(),
    };
    for skipped in plugins.skipped() {
        eprintln!(
            "plugin_manifest_skipped file={} code={}",
            skipped.path.display(),
            skipped.reason.code()
        );
    }
    // The provider catalogue is independent of the plugin catalogue: a platform
    // may be listed with `login = manual` before this build can drive its flow.
    // A configured directory that cannot be read is fatal for the same reason a
    // plugin directory is — an empty catalogue would silently hide every platform.
    let providers = match args.provider_dir.as_deref() {
        Some(directory) => gateway_plugin_registry::providers::load_provider_dir(directory)
            .map_err(|_| anyhow::anyhow!("provider directory could not be read"))?,
        None => gateway_plugin_registry::providers::ProviderCatalog::default(),
    };
    for skipped in providers.skipped() {
        eprintln!(
            "provider_manifest_skipped file={} code={}",
            skipped.manifest, skipped.code
        );
    }
    // G6: the legacy plugin-execution reconciliation wrote only to `sources`.
    // Connections carry their own implementation identity and are validated when
    // created/updated, so there is nothing left for startup to reconcile.
    let mut allowed_hosts = vec![
        "127.0.0.1".into(),
        "localhost".into(),
        "::1".into(),
        args.host.to_string(),
    ];
    allowed_hosts.extend(args.allow_host);
    // OTLP export is opt-in through GATEWAY_OTLP_ENDPOINT. A misconfigured
    // endpoint is reported and the gateway still starts: an observability
    // feature must never be the reason the product does not boot.
    let otlp = match gateway_control::otlp::OtlpConfig::from_env() {
        Ok(Some(config)) => {
            eprintln!(
                "otlp_export enabled endpoint={} sample={}",
                config.endpoint, config.sample
            );
            Some(gateway_control::otlp::OtlpExporter::spawn(config))
        }
        Ok(None) => None,
        Err(error) => {
            eprintln!("otlp_export_disabled reason={error}");
            None
        }
    };
    let state = GatewayContext {
        store,
        // Packages are materialised here when enabled: a package with runtime
        // dependencies needs a real `node_modules` on disk.
        data_dir: Some(args.data_dir.clone()),
        vault,
        relay: OpenAiRelay::new()?,
        plugins: Arc::new(plugins),
        admin_token: args.admin_token.map(Arc::new),
        allowed_hosts: Arc::new(allowed_hosts),
        trust_forwarded_host: args.trust_proxy,
        metrics: Arc::new(gateway_control::metrics::Metrics::new()),
        // Admission limits come from GATEWAY_MAX_IN_FLIGHT / _QUEUE_LIMIT /
        // _QUEUE_WAIT_MS; with no value set this registry never waits.
        lanes: Arc::new(gateway_control::lanes::LaneRegistry::from_env()),
        first_byte: Arc::new(gateway_control::first_byte::FirstByteTimeout::from_env()),
        subscription_refresh: Arc::default(),
        renew_backoff: Arc::default(),
        checkin_ledger: Arc::default(),
        auth_flows: Arc::default(),
        login_flows: Arc::default(),
        loopbacks: Arc::default(),
        providers: Arc::new(providers),
        allowances: Arc::default(),
        routing_cursors: Arc::default(),
        progress: Arc::default(),
        otlp,
    };
    // G6: prune the auto-collected `free` group to connection members once at
    // startup. Legacy `src_...` members are retained as rows only until this
    // rewrite; the group itself never routes to them again.
    if let Err(error) = gateway_control::groups::sync_free_group(&state) {
        eprintln!("free_group_sync_failed code={}", error.body.error.code);
    }
    // Load the allowance readings the last run cached, so the first request sees
    // what we already knew instead of treating every member as unknown until the
    // background loop's first pass.
    gateway_control::allowance::load_cached(&state);
    // Enabled provider packages get their factory sidecar now, so a timer that
    // reports vendor load runs from boot instead of after the first request.
    gateway_control::provider_timer::start_enabled(&state);
    // Keep idle sign-ins alive so a vendor session that dies with its token does
    // not lapse an account nobody used for a while (magpie KeepPluginsSignedIn).
    let keepalive = tokio::spawn(gateway_control::subscriptions::keepalive_loop(
        state.clone(),
    ));
    let checkin = tokio::spawn(gateway_control::subscriptions::checkin_loop(state.clone()));
    // Refresh allowance readings in the background: the routing strategies read
    // them on every group miss, and running the package's hook there would add a
    // Node process to each request.
    let allowances = tokio::spawn(gateway_control::allowance::allowance_loop(state.clone()));
    let app = Router::new()
        .route("/healthz", get(|| async { Json(json!({"status":"ok"})) }))
        .route(
            "/readyz",
            get(|| async { Json(json!({"status":"ready","scope":"local_single_node"})) }),
        )
        .merge(gateway_control::router(state))
        .merge(web::router());
    let listener = tokio::net::TcpListener::bind(SocketAddr::new(args.host, args.port)).await?;
    println!(
        "gateway-next v{} preview http://{}/app/",
        env!("CARGO_PKG_VERSION"),
        listener.local_addr()?
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown())
        .await?;
    keepalive.abort();
    checkin.abort();
    allowances.abort();
    if let Some(task) = mock_task {
        task.abort();
    }
    Ok(())
}
/// How long an in-flight stream may hold up process exit after a stop signal.
/// Seven seconds is the default in the reference deployment and short enough for
/// a container orchestrator's own grace period; `GATEWAY_DRAIN_SECS` overrides it.
const DEFAULT_DRAIN_SECS: u64 = 7;

fn drain_secs() -> u64 {
    std::env::var("GATEWAY_DRAIN_SECS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|value| (1..=300).contains(value))
        .unwrap_or(DEFAULT_DRAIN_SECS)
}

async fn shutdown() {
    wait_for_stop_signal().await;
    let seconds = drain_secs();
    eprintln!("shutdown_signal received drain_secs={seconds}");
    // Axum stops accepting immediately once this future resolves and waits for
    // existing connections. A client can hold a stream open for minutes; the
    // process must still leave within the deployment's grace period, so a timer
    // ends it after the drain budget instead of waiting forever.
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(seconds)).await;
        eprintln!("shutdown_drain_timeout");
        std::process::exit(0);
    });
}

async fn wait_for_stop_signal() {
    // SIGTERM is what Docker, systemd and Kubernetes send. Handling only Ctrl+C
    // meant the process was killed outright after the grace period, truncating
    // streams that a graceful stop would have let finish.
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
