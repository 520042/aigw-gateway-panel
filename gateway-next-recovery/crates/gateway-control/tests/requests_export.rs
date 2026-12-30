//! `/api/v1/requests/export.csv`: the Activity page's rows as a spreadsheet.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use gateway_control::{router, GatewayContext};
use gateway_credentials::Vault;
use gateway_domain::{RequestRecord, Usage};
use gateway_plugin_registry::PluginCatalog;
use gateway_relay::OpenAiRelay;
use gateway_storage::Store;
use std::sync::Arc;
use tower::ServiceExt;

fn context(dir: &std::path::Path) -> GatewayContext {
    GatewayContext {
        store: Arc::new(Store::open(&dir.join("db.sqlite")).unwrap()),
        data_dir: Some(dir.join("data")),
        vault: Arc::new(Vault::open(&dir.join("key")).unwrap()),
        relay: OpenAiRelay::new().unwrap(),
        plugins: Arc::new(PluginCatalog::with_builtins()),
        admin_token: None,
        allowed_hosts: Arc::new(vec!["localhost".into(), "127.0.0.1".into()]),
        trust_forwarded_host: false,
        metrics: Arc::new(gateway_control::metrics::Metrics::new()),
        lanes: Arc::new(gateway_control::lanes::LaneRegistry::default()),
        first_byte: Arc::new(gateway_control::first_byte::FirstByteTimeout::default()),
        subscription_refresh: Arc::default(),
        renew_backoff: Arc::default(),
        checkin_ledger: Arc::default(),
        auth_flows: Arc::default(),
        login_flows: Arc::default(),
        loopbacks: Arc::default(),
        providers: Arc::new(gateway_plugin_registry::providers::ProviderCatalog::default()),
        allowances: Arc::default(),
        routing_cursors: Arc::default(),
        progress: Arc::default(),
        otlp: None,
    }
}

fn record(state: &GatewayContext, id: &str, model: &str, agent: Option<&str>) {
    state
        .store
        .record(&RequestRecord {
            id: id.into(),
            source_id: "pc_a".into(),
            model: model.into(),
            key_id: Some("key_1".into()),
            status: "success".into(),
            status_code: 200,
            error_code: None,
            stream: false,
            ttfb_ms: None,
            duration_ms: 12,
            usage: Usage {
                input_tokens: Some(7),
                output_tokens: Some(3),
                total_tokens: Some(10),
                ..Default::default()
            },
            agent: agent.map(str::to_owned),
            purpose: None,
            cost_usd: None,
            created_at: 1_700_000_000_000,
        })
        .unwrap();
}

#[tokio::test]
async fn exports_the_request_log_as_a_downloadable_csv() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    record(&state, "req_1", "plain/model", None);
    record(&state, "req_2", "@preset/x", Some("a,b"));

    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/requests/export.csv")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let content_type = response
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(content_type.starts_with("text/csv"), "{content_type}");
    let disposition = response
        .headers()
        .get("content-disposition")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(disposition.contains("attachment"), "{disposition}");
    assert!(disposition.contains("requests.csv"), "{disposition}");

    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert_eq!(
        lines[0],
        gateway_control::request_csv::COLUMNS.join(","),
        "{text}"
    );
    // A comma in a field is quoted; a model id starting with `@` is guarded
    // from Excel's formula parser.
    assert!(text.contains("\"a,b\""), "{text}");
    assert!(text.contains("'@preset/x"), "{text}");
    // Unknown values are empty cells, not zeros. The list order is the store's
    // (newest first), so find the plain row rather than indexing it.
    let plain = lines
        .iter()
        .find(|line| line.contains("plain/model"))
        .expect("plain row exported");
    let cells: Vec<&str> = plain.split(',').collect();
    assert_eq!(cells.len(), gateway_control::request_csv::COLUMNS.len(), "{plain}");
    assert_eq!(cells[9], "", "ttfb_ms unknown -> empty: {plain}");
    assert_eq!(cells[18], "", "cost_usd unknown -> empty: {plain}");
    assert_eq!(cells[11], "7", "input_tokens: {plain}");
}

#[tokio::test]
async fn the_reasoning_split_reaches_the_csv_column() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    // One row with a reported split, one without: the column must show 9 and an
    // empty cell, never 0.
    let thinking = gateway_domain::Usage {
        input_tokens: Some(10),
        output_tokens: Some(40),
        total_tokens: Some(50),
        reasoning_tokens: Some(9),
        ..Default::default()
    };
    state
        .store
        .record(&RequestRecord {
            id: "req_thinking".into(),
            source_id: "pc_a".into(),
            model: "reasoner".into(),
            key_id: None,
            status: "success".into(),
            status_code: 200,
            error_code: None,
            stream: true,
            ttfb_ms: Some(200),
            duration_ms: 1_000,
            usage: thinking.clone(),
            agent: None,
            purpose: None,
            cost_usd: None,
            created_at: 1_700_000_000_000,
        })
        .unwrap();
    record(&state, "req_plain", "plain", None);

    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/requests/export.csv")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        gateway_control::request_csv::COLUMNS.join(","),
        "{lines:?}"
    );
    let row = lines
        .iter()
        .find(|line| line.contains("reasoner"))
        .expect("reasoning row exported");
    assert!(row.ends_with(",9"), "{row}");
    let plain = lines
        .iter()
        .find(|line| line.contains("plain"))
        .expect("plain row exported");
    assert!(plain.ends_with(','), "unreported split is an empty cell: {plain}");
}

#[tokio::test]
async fn exports_past_the_console_page_of_200() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    for index in 0..205 {
        record(&state, &format!("req_{index}"), "m", None);
    }
    let get = |uri: &'static str| {
        Request::builder()
            .method("GET")
            .uri(uri)
            .header("host", "localhost")
            .body(Body::empty())
            .unwrap()
    };
    // The JSON page is still capped at 200.
    let page = router(state.clone()).oneshot(get("/api/v1/requests")).await.unwrap();
    let page_bytes = to_bytes(page.into_body(), 1 << 22).await.unwrap();
    let page_json: Vec<serde_json::Value> = serde_json::from_slice(&page_bytes).unwrap();
    assert_eq!(page_json.len(), 200);

    let response = router(state.clone())
        .oneshot(get("/api/v1/requests/export.csv"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 1 << 22).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 206, "header + 205 rows");
    assert_eq!(lines[0], gateway_control::request_csv::COLUMNS.join(","));
}

#[tokio::test]
async fn an_empty_log_still_exports_the_header_row() {
    let dir = tempfile::tempdir().unwrap();
    let state = context(dir.path());
    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/requests/export.csv")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let response = router(state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert_eq!(text, format!("{}\n", gateway_control::request_csv::COLUMNS.join(",")));
}
