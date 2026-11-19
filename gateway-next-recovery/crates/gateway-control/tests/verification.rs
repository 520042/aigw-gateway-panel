use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use gateway_control::{
    verification::{self, VerificationRunner},
    GatewayContext,
};
use gateway_credentials::Vault;
use gateway_domain::{AuthKind, Source, VerificationSettings};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct Traffic {
    bodies: Vec<Value>,
    active: usize,
    peak: usize,
    by_source: HashMap<String, usize>,
    source_peak: usize,
}
struct Active {
    traffic: Arc<Mutex<Traffic>>,
    source: String,
}
impl Drop for Active {
    fn drop(&mut self) {
        let mut t = self.traffic.lock().unwrap();
        t.active -= 1;
        *t.by_source.get_mut(&self.source).unwrap() -= 1;
    }
}
async fn mock(
    State(traffic): State<Arc<Mutex<Traffic>>>,
    axum::extract::Path(source): axum::extract::Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let model = body["model"].as_str().unwrap().to_owned();
    {
        let mut t = traffic.lock().unwrap();
        t.bodies.push(body);
        t.active += 1;
        t.peak = t.peak.max(t.active);
        let n = t.by_source.entry(source.clone()).or_default();
        *n += 1;
        let n = *n;
        t.source_peak = t.source_peak.max(n);
    }
    let _active = Active { traffic, source };
    if model.starts_with("slow") {
        tokio::time::sleep(Duration::from_millis(450)).await;
    }
    if model == "hanging" {
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
    match model.as_str() {
        "auth" => (StatusCode::UNAUTHORIZED, "credential secret-provider-message").into_response(),
        "missing" => (StatusCode::NOT_FOUND, "private endpoint").into_response(),
        "rate" => (StatusCode::TOO_MANY_REQUESTS, "secret").into_response(),
        "quota" => Json(json!({"error":{"code":"insufficient_quota","message":"secret-provider-message"}})).into_response(),
        "empty" => Json(json!({"choices":[{"message":{"role":"assistant","content":"  \n\t"}}]})).into_response(),
        "wrong-role" => Json(json!({"choices":[{"message":{"role":"user","content":"OK"}}]})).into_response(),
        "oversize" => Json(json!({"choices":[{"message":{"role":"assistant","content":"x".repeat(1024*1024)}}]})).into_response(),
        "not-json" => ([("content-type", "text/html")], "<html>secret</html>").into_response(),
        _ => Json(json!({"choices":[{"message":{"role":"assistant","content":"A meaningful answer, not exactly OK."},"finish_reason":"length"}],
            "usage":{"prompt_tokens":4,"completion_tokens":8,"total_tokens":12}})).into_response(),
    }
}
struct Mock {
    base: String,
    traffic: Arc<Mutex<Traffic>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn server() -> Mock {
    let traffic = Arc::new(Mutex::new(Traffic::default()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/:source/chat/completions", post(mock))
        .with_state(traffic.clone());
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Mock {
        base,
        traffic,
        task,
    }
}
fn context(dir: &std::path::Path) -> GatewayContext {
    GatewayContext {
        store: Arc::new(Store::open(&dir.join("db.sqlite")).unwrap()),
        vault: Arc::new(Vault::open(&dir.join("key")).unwrap()),
        relay: OpenAiRelay::new().unwrap(),
        plugins: Arc::new(PluginCatalog::with_builtins()),
        admin_token: None,
        allowed_hosts: Arc::new(vec!["localhost".into()]),
        // Tests exercise the direct case unless they say otherwise.
        trust_forwarded_host: false,
        metrics: Arc::new(gateway_control::metrics::Metrics::new()),
        subscription_refresh: Arc::default(),
        auth_flows: Arc::default(),
        login_flows: Arc::default(),
        // A test context has no catalogue unless the case is about one.
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
    }
}
fn source(ctx: &GatewayContext, server: &Mock, id: &str, models: &[&str]) {
    ctx.store
        .save_source(
            Source {
                id: id.into(),
                name: id.into(),
                base_url: format!("{}/{}", server.base, id),
                auth_kind: AuthKind::None,
                plugin_id: "openai-compatible".into(),
                provider_id: None,
                enabled: true,
                allow_private: true,
                is_demo: false,
                models: models.iter().map(|m| (*m).into()).collect(),
                has_secret: false,
                status: "untested".into(),
                last_error: None,
                updated_at: gateway_domain::now_ms(),
            },
            None,
        )
        .unwrap();
}
fn enqueue(ctx: &GatewayContext, id: &str, models: &[&str]) {
    let revision = ctx.store.probe_source(id).unwrap().unwrap().revision;
    ctx.store
        .enqueue_verification(
            id,
            revision,
            &models.iter().map(|m| (*m).into()).collect::<Vec<_>>(),
            "manual",
            false,
        )
        .unwrap()
        .unwrap();
}
async fn finished(ctx: &GatewayContext, id: &str) -> gateway_domain::VerificationState {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let state = ctx.store.verification_state(id).unwrap();
            if !state.batches.is_empty()
                && state
                    .batches
                    .iter()
                    .all(|b| b.queued == 0 && b.running == 0)
            {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("queued verification should finish")
}
async fn started(server: &Mock) {
    tokio::time::timeout(Duration::from_secs(4), async {
        while server.traffic.lock().unwrap().bodies.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn reads_are_passive_and_manual_test_uses_fixed_bounded_prompt_and_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let server = server().await;
    let ctx = context(dir.path());
    source(&ctx, &server, "a", &["answer"]);
    let runner = VerificationRunner::start(ctx.clone()).ok().unwrap();
    for _ in 0..3 {
        let _ = verification::state(State(ctx.clone()), axum::extract::Path("a".into()))
            .await
            .ok()
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(server.traffic.lock().unwrap().bodies.is_empty());
    let result = verification::test_model(ctx.clone(), "a".into(), "answer".into())
        .await
        .ok()
        .unwrap();
    assert_eq!(result["status"], "available");
    assert_eq!(result["applied"], true);
    assert!(result["request_id"].as_str().unwrap().starts_with("req_"));
    let body = server.traffic.lock().unwrap().bodies[0].clone();
    assert_eq!(
        body["messages"],
        json!([{"role":"user","content":"Reply OK."}])
    );
    assert_eq!(body["max_tokens"], 8);
    assert_eq!(body["stream"], false);
    assert!(body["temperature"].is_null());
    let journal = ctx.store.requests().unwrap();
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].status, "success");
    assert_eq!(journal[0].usage.output_tokens, Some(8));
    let encoded = serde_json::to_string(&journal).unwrap();
    assert!(!encoded.contains("Reply OK") && !encoded.contains("meaningful answer"));
    runner.stop().await;
}

#[tokio::test]
async fn two_global_workers_never_overlap_a_source() {
    let dir = tempfile::tempdir().unwrap();
    let server = server().await;
    let ctx = context(dir.path());
    for id in ["a", "b", "c"] {
        source(&ctx, &server, id, &["slow-a", "slow-b"]);
    }
    let runner = VerificationRunner::start(ctx.clone()).ok().unwrap();
    for id in ["a", "b", "c"] {
        enqueue(&ctx, id, &["slow-a", "slow-b"]);
    }
    for id in ["a", "b", "c"] {
        let state = finished(&ctx, id).await;
        assert_eq!(state.checks.len(), 2);
        assert!(state.checks.iter().all(|c| c.status == "available"));
    }
    {
        let t = server.traffic.lock().unwrap();
        assert_eq!(t.bodies.len(), 6);
        assert_eq!(t.peak, 2);
        assert_eq!(t.source_peak, 1);
    }
    runner.stop().await;
}

#[tokio::test]
async fn malformed_and_transient_responses_are_inconclusive_but_404_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let server = server().await;
    let ctx = context(dir.path());
    let models = [
        "empty",
        "wrong-role",
        "oversize",
        "not-json",
        "rate",
        "missing",
    ];
    source(&ctx, &server, "a", &models);
    let runner = VerificationRunner::start(ctx.clone()).ok().unwrap();
    enqueue(&ctx, "a", &models);
    let state = finished(&ctx, "a").await;
    assert_eq!(state.checks.len(), models.len());
    for check in &state.checks {
        assert_eq!(
            check.status,
            if check.model == "missing" {
                "unavailable"
            } else {
                "inconclusive"
            }
        );
        assert!(!check.error_code.as_ref().unwrap().contains("secret"));
    }
    assert!(state
        .checks
        .iter()
        .any(|c| c.error_code.as_deref() == Some("upstream_response_too_large")));
    runner.stop().await;
}

#[tokio::test]
async fn authentication_and_quota_errors_cancel_rest_of_batch_without_leaking_messages() {
    let dir = tempfile::tempdir().unwrap();
    let server = server().await;
    let ctx = context(dir.path());
    source(&ctx, &server, "a", &["auth", "answer"]);
    source(&ctx, &server, "b", &["quota", "answer"]);
    let runner = VerificationRunner::start(ctx.clone()).ok().unwrap();
    enqueue(&ctx, "a", &["auth", "answer"]);
    enqueue(&ctx, "b", &["quota", "answer"]);
    for id in ["a", "b"] {
        let state = finished(&ctx, id).await;
        assert_eq!(state.checks.len(), 1);
        assert_eq!(state.checks[0].status, "unavailable");
        assert_eq!(state.batches[0].cancelled, 1);
        assert!(!serde_json::to_string(&state)
            .unwrap()
            .contains("secret-provider-message"));
    }
    assert_eq!(server.traffic.lock().unwrap().bodies.len(), 2);
    runner.stop().await;
}

#[tokio::test]
async fn config_changes_cancel_inflight_and_never_apply_obsolete_results() {
    let dir = tempfile::tempdir().unwrap();
    let server = server().await;
    let ctx = context(dir.path());
    source(&ctx, &server, "a", &["hanging"]);
    let runner = VerificationRunner::start(ctx.clone()).ok().unwrap();
    enqueue(&ctx, "a", &["hanging"]);
    started(&server).await;
    let old = ctx.store.source("a").unwrap().unwrap();
    let mut changed = old.source.clone();
    changed.enabled = false;
    ctx.store
        .save_source_if_current(&old, changed, None)
        .unwrap()
        .unwrap();
    let state = finished(&ctx, "a").await;
    assert!(state.checks.is_empty());
    tokio::time::timeout(Duration::from_secs(2), runner.stop())
        .await
        .unwrap();
    let journal = ctx.store.requests().unwrap();
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].status, "cancelled");
}

#[tokio::test]
async fn opt_out_cancels_automatic_work_shutdown_drains_and_restart_never_replays() {
    let dir = tempfile::tempdir().unwrap();
    let server = server().await;
    let ctx = context(dir.path());
    source(&ctx, &server, "a", &["hanging", "answer"]);
    ctx.store
        .set_verification_settings(
            "a",
            &VerificationSettings {
                enabled: true,
                models: vec!["hanging".into(), "answer".into()],
            },
        )
        .unwrap();
    let runner = VerificationRunner::start(ctx.clone()).ok().unwrap();
    let revision = ctx.store.probe_source("a").unwrap().unwrap().revision;
    ctx.store
        .enqueue_verification(
            "a",
            revision,
            &["hanging".into(), "answer".into()],
            "created",
            true,
        )
        .unwrap()
        .unwrap();
    started(&server).await;
    ctx.store
        .set_verification_settings("a", &VerificationSettings::default())
        .unwrap();
    let state = finished(&ctx, "a").await;
    assert!(state.checks.is_empty());
    tokio::time::timeout(Duration::from_secs(2), runner.stop())
        .await
        .unwrap();
    assert_eq!(ctx.store.requests().unwrap()[0].status, "cancelled");
    enqueue(&ctx, "a", &["answer"]);
    let restarted = VerificationRunner::start(ctx.clone()).ok().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let state = ctx.store.verification_state("a").unwrap();
    assert_eq!(state.batches[0].status, "interrupted");
    assert_eq!(server.traffic.lock().unwrap().bodies.len(), 1);
    restarted.stop().await;
}
