mod mock;
mod run_lock;
mod web;
use axum::{routing::get, Json, Router};
use clap::Parser;
use gateway_control::GatewayContext;
use gateway_credentials::Vault;
use gateway_domain::{now_ms, AuthKind, Source};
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
    /// Start an ephemeral loopback mock and seed a clearly labeled demo source.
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
        let demo = Source {
            id: "demo-local".into(),
            name: "Local mock / 本地演示".into(),
            base_url: format!("http://{address}/v1"),
            auth_kind: AuthKind::None,
            plugin_id: gateway_plugin_registry::default_plugin_id().into(),
            provider_id: None,
            enabled: true,
            allow_private: true,
            is_demo: true,
            models: vec!["demo-chat".into()],
            has_secret: false,
            status: "demo".into(),
            last_error: None,
            updated_at: now_ms(),
        };
        store.save_source(demo, None)?;
    } else if let Some(mut demo) = store.source("demo-local")? {
        if demo.source.is_demo {
            demo.source.enabled = false;
            demo.source.status = "offline".into();
            store.save_source(demo.source, None)?;
        }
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
    // Align stored verification state with this catalog before any worker starts.
    // A manifest edited between restarts must not leave old "available" checks
    // looking current; this never probes or enqueues anything.
    let identities = plugins.execution_identities();
    let invalidated = store.reconcile_plugin_execution(&identities)?;
    if invalidated > 0 {
        eprintln!("plugin_execution_changed sources_invalidated={invalidated}");
    }
    let mut allowed_hosts = vec![
        "127.0.0.1".into(),
        "localhost".into(),
        "::1".into(),
        args.host.to_string(),
    ];
    allowed_hosts.extend(args.allow_host);
    let state = GatewayContext {
        store,
        vault,
        relay: OpenAiRelay::new()?,
        plugins: Arc::new(plugins),
        admin_token: args.admin_token.map(Arc::new),
        allowed_hosts: Arc::new(allowed_hosts),
        trust_forwarded_host: args.trust_proxy,
        metrics: Arc::new(gateway_control::metrics::Metrics::new()),
        subscription_refresh: Arc::default(),
        auth_flows: Arc::default(),
        login_flows: Arc::default(),
        providers: Arc::new(providers),
    };
    let verifier = gateway_control::verification::VerificationRunner::start(state.clone())
        .map_err(|_| anyhow::anyhow!("verification worker initialization failed"))?;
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
    verifier.stop().await;
    if let Some(task) = mock_task {
        task.abort();
    }
    Ok(())
}
async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
}
