//! OTLP/HTTP export of finished requests (the last P1 "observability depth" item).
//!
//! Every finished `RequestRecord` becomes one OTLP span and is sent to the
//! operator's collector as JSON (`ExportTraceServiceRequest`, OTLP/HTTP 1.x).
//! JSON rather than protobuf on purpose: the payload is built by hand with
//! `serde_json` — no generated proto code, no new crate — and every collector
//! that speaks OTLP/HTTP accepts `application/json`.
//!
//! The export is fire-and-forget on a background task: `Journal::finish` calls
//! [`OtlpExporter::enqueue`] which only pushes onto a bounded queue, so a dead
//! or slow collector can never add latency to a chat request. The queue drops
//! the oldest span when full rather than growing without bound; drops are
//! counted and the count is exposed through [`OtlpStatus`].
//!
//! Off by default: no endpoint configured, no client, no timers.
//!
//! Configuration, environment first and `GATEWAY_OTLP_*` only (matching how the
//! rest of the gateway's knobs are read):
//!
//! | variable | meaning |
//! |---|---|
//! | `GATEWAY_OTLP_ENDPOINT` | full URL of the collector's `/v1/traces` endpoint. Unset = disabled. Only `http://` and `https://` are accepted. |
//! | `GATEWAY_OTLP_HEADERS` | optional `key=value,key=value` extra headers (for a collector's token). |
//! | `GATEWAY_OTLP_SAMPLE` | `0..=1` fraction of requests exported, default `1`. |
//!
//! No prompt, response text, credential or account e-mail is ever part of the
//! span: the attributes are the same allowlisted metadata the request record
//! and the CSV export carry.

use crate::error::ApiError;
use gateway_domain::RequestRecord;
use serde::Serialize;
use serde_json::json;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::Notify;

/// How many finished spans may wait for the exporter before the oldest is
/// dropped. A burst larger than this with a slow collector loses spans rather
/// than growing the process.
pub const QUEUE_CAPACITY: usize = 1024;

/// How long one export POST may take before it is abandoned.
pub const EXPORT_TIMEOUT_SECS: u64 = 10;

/// The span name every exported request gets.
pub const SPAN_NAME: &str = "gateway.request";

/// `service.name` on the ResourceSpans; what a collector groups by.
pub const SERVICE_NAME: &str = "gateway-next";

/// Why the exporter is not running, or what it was configured with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OtlpState {
    NotImplemented,
    Configured,
}

/// What the operator can see about the exporter, from `GET /api/v1/otlp`.
#[derive(Debug, Clone, Serialize)]
pub struct OtlpStatus {
    /// `true` when an endpoint is configured and the exporter task runs.
    pub enabled: bool,
    /// The configured URL (may include a path; never a credential).
    pub endpoint: Option<String>,
    /// Headers by *name* only. A value may be a token, so values are never echoed.
    pub header_names: Vec<String>,
    /// Sample rate in 0..=1.
    pub sample_rate: f64,
    /// Spans accepted into the queue since start (after sampling).
    pub queued: u64,
    /// Spans dropped because the queue was full.
    pub dropped: u64,
    /// Export POSTs that completed with a 2xx.
    pub delivered: u64,
    /// Export POSTs that failed (network error, timeout or non-2xx), after retries.
    pub failed: u64,
    /// The last error text, for the operator's eyes. Cleared on the next success.
    pub last_error: Option<String>,
}

/// Parsed configuration. Kept apart from the exporter so it can be tested
/// without a network and so `parse` can be the single place that validates.
#[derive(Debug, Clone, PartialEq)]
pub struct OtlpConfig {
    pub endpoint: String,
    pub headers: Vec<(String, String)>,
    pub sample: f64,
}

impl OtlpConfig {
    /// Read from the environment. `None` when `GATEWAY_OTLP_ENDPOINT` is unset
    /// or empty; an endpoint that is not http(s) is an error, not a silent
    /// disable: a typo must be visible.
    pub fn from_env() -> Result<Option<Self>, String> {
        let endpoint = std::env::var("GATEWAY_OTLP_ENDPOINT")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let Some(endpoint) = endpoint else {
            return Ok(None);
        };
        let headers = parse_headers(&std::env::var("GATEWAY_OTLP_HEADERS").unwrap_or_default());
        let sample = parse_sample(&std::env::var("GATEWAY_OTLP_SAMPLE").unwrap_or_default())?;
        Self::new(endpoint, headers, sample).map(Some)
    }

    pub fn new(
        endpoint: String,
        headers: Vec<(String, String)>,
        sample: f64,
    ) -> Result<Self, String> {
        let endpoint = endpoint.trim().to_string();
        if !(endpoint.starts_with("http://") || endpoint.starts_with("https://")) {
            return Err(format!(
                "GATEWAY_OTLP_ENDPOINT must start with http:// or https://: {endpoint:?}"
            ));
        }
        if !sample.is_finite() || !(0.0..=1.0).contains(&sample) {
            return Err(format!("GATEWAY_OTLP_SAMPLE must be 0..1: {sample:?}"));
        }
        for (name, _) in &headers {
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(format!("GATEWAY_OTLP_HEADERS has an invalid name: {name:?}"));
            }
        }
        Ok(Self {
            endpoint,
            headers,
            sample,
        })
    }

    /// Whether this request is exported, by the sample rate.
    ///
    /// A deterministic hash of the request id (not a random draw): the same
    /// request is always the same side of the line, so a retry or a replay
    /// never duplicates or loses its span, and a 1.0 rate is exactly "all".
    pub fn sample(&self, request_id: &str) -> bool {
        if self.sample >= 1.0 {
            return true;
        }
        if self.sample <= 0.0 {
            return false;
        }
        let bucket = hash_fraction(request_id);
        bucket < self.sample
    }
}

/// `key=value,key=value` -> pairs. A pair without `=` is ignored; whitespace
/// around names and values is trimmed. Values may contain `=` (split at the
/// first), which a signed token does.
fn parse_headers(raw: &str) -> Vec<(String, String)> {
    raw.split(',')
        .filter_map(|pair| {
            let (name, value) = pair.split_once('=')?;
            let name = name.trim();
            let value = value.trim();
            (!name.is_empty()).then(|| (name.to_string(), value.to_string()))
        })
        .collect()
}

fn parse_sample(raw: &str) -> Result<f64, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(1.0);
    }
    raw.parse::<f64>()
        .map_err(|_| format!("GATEWAY_OTLP_SAMPLE is not a number: {raw:?}"))
}

/// A stable fraction in `[0, 1)` from the request id.
///
/// FNV-1a over the bytes, then a splitmix64 finalizer. The finalizer is not
/// decoration: FNV-1a alone leaves sequential ids (`req_0`, `req_1`, ...)
/// clustered — measured 190 of 200 sampled at 0.5 — because the low bits move
/// in a pattern. Not cryptographic; it only has to be even and stable.
fn hash_fraction(value: &str) -> f64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash ^= hash >> 30;
    hash = hash.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    hash ^= hash >> 27;
    hash = hash.wrapping_mul(0x94d0_49bb_1331_11eb);
    hash ^= hash >> 31;
    // 53 significant bits: exactly representable in f64.
    ((hash >> 11) as f64) / ((1u64 << 53) as f64)
}

/// One finished request, queued for export.
#[derive(Debug)]
struct PendingSpan {
    record: RequestRecord,
}

/// Shared state the exporter task reads and the HTTP surface inspects.
#[derive(Debug)]
struct Shared {
    config: OtlpConfig,
    queue: Mutex<VecDeque<PendingSpan>>,
    /// Wakes the exporter task when something is queued.
    wake: Notify,
    queued: AtomicU64,
    dropped: AtomicU64,
    delivered: AtomicU64,
    failed: AtomicU64,
    last_error: Mutex<Option<String>>,
    /// Test-only watcher: poked after every export POST settles. Lets a test
    /// wait for the outcome instead of notifying from production code.
    settled: Mutex<Option<tokio::sync::watch::Sender<u64>>>,
}

/// The handle `GatewayContext` carries. Cloning is cheap (an `Arc`), and an
/// unconfigured exporter is `None` on the context.
#[derive(Debug, Clone)]
pub struct OtlpExporter {
    shared: Arc<Shared>,
}

impl OtlpExporter {
    /// Start the background task for a parsed configuration.
    ///
    /// The task lives as long as the process (there is no shutdown path a
    /// request could trigger); tests get the same handle and drop the runtime.
    pub fn spawn(config: OtlpConfig) -> Self {
        let exporter = Self {
            shared: Arc::new(Shared {
                config,
                queue: Mutex::new(VecDeque::new()),
                wake: Notify::new(),
                queued: AtomicU64::new(0),
                dropped: AtomicU64::new(0),
                delivered: AtomicU64::new(0),
                failed: AtomicU64::new(0),
                last_error: Mutex::new(None),
                settled: Mutex::new(None),
            }),
        };
        let worker = exporter.clone();
        tokio::spawn(async move { worker.run().await });
        exporter
    }

    /// Queue one finished request. Never blocks and never fails: a full queue
    /// drops the oldest span, and a sampled-out request is not queued at all.
    pub fn enqueue(&self, record: &RequestRecord) {
        if !self.shared.config.sample(&record.id) {
            return;
        }
        let mut queue = self
            .shared
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if queue.len() >= QUEUE_CAPACITY {
            queue.pop_front();
            self.shared.dropped.fetch_add(1, Ordering::Relaxed);
        }
        queue.push_back(PendingSpan {
            record: record.clone(),
        });
        drop(queue);
        self.shared.queued.fetch_add(1, Ordering::Relaxed);
        self.shared.wake.notify_one();
    }

    /// The operator's view: configuration plus counters.
    pub fn status(&self) -> OtlpStatus {
        OtlpStatus {
            enabled: true,
            endpoint: Some(self.shared.config.endpoint.clone()),
            header_names: self
                .shared
                .config
                .headers
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
            sample_rate: self.shared.config.sample,
            queued: self.shared.queued.load(Ordering::Relaxed),
            dropped: self.shared.dropped.load(Ordering::Relaxed),
            delivered: self.shared.delivered.load(Ordering::Relaxed),
            failed: self.shared.failed.load(Ordering::Relaxed),
            last_error: self
                .shared
                .last_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        }
    }

    async fn run(self) {
        let client = match reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(EXPORT_TIMEOUT_SECS))
            .build()
        {
            Ok(client) => client,
            Err(error) => {
                self.note_error(format!("client: {error}"));
                return;
            }
        };
        loop {
            // Take whatever is queued, up to one batch, then wait for a wake.
            let batch = self.take_batch();
            if batch.is_empty() {
                self.shared.wake.notified().await;
                continue;
            }
            self.export_batch(&client, &batch).await;
        }
    }

    fn take_batch(&self) -> Vec<PendingSpan> {
        const BATCH: usize = 64;
        let mut queue = self
            .shared
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let count = queue.len().min(BATCH);
        queue.drain(..count).collect()
    }

    async fn export_batch(&self, client: &reqwest::Client, batch: &[PendingSpan]) {
        let body = encode_export_request(batch.iter().map(|span| &span.record));
        let mut request = client
            .post(&self.shared.config.endpoint)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body);
        for (name, value) in &self.shared.config.headers {
            request = request.header(name.as_str(), value.as_str());
        }
        let mut last_error = String::new();
        // Three tries, 250 ms / 1 s apart: a collector restarting is the usual
        // reason for a failure and is over well inside that.
        for attempt in 0..3u32 {
            match request.try_clone() {
                Some(cloned) => match cloned.send().await {
                    Ok(response) if response.status().is_success() => {
                        self.shared.delivered.fetch_add(1, Ordering::Relaxed);
                        *self
                            .shared
                            .last_error
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = None;
                        self.settled();
                        return;
                    }
                    Ok(response) => {
                        last_error = format!("collector answered {}", response.status().as_u16());
                    }
                    Err(error) => last_error = format!("send: {error}"),
                },
                None => {
                    last_error = "request body was consumed before retry".into();
                }
            }
            if attempt < 2 {
                tokio::time::sleep(std::time::Duration::from_millis(250 * (1 << attempt))).await;
            }
        }
        self.shared.failed.fetch_add(1, Ordering::Relaxed);
        self.note_error(last_error);
        self.settled();
    }

    /// Wait until the next export POST settles (success or final failure).
    /// Test hook: returns a watch receiver; the value is a monotonic count.
    pub fn settle_watch(&self) -> tokio::sync::watch::Receiver<u64> {
        let (sender, receiver) = tokio::sync::watch::channel(0u64);
        *self.shared.settled.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
        receiver
    }

    fn settled(&self) {
        let guard = self.shared.settled.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(sender) = guard.as_ref() {
            let next = *sender.borrow() + 1;
            let _ = sender.send(next);
        }
    }

    fn note_error(&self, message: String) {
        eprintln!("otlp_export_failed error={message}");
        *self
            .shared
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(message);
    }
}

/// `GET /api/v1/otlp` — whether export is on and how it is doing. Falls back to
/// a disabled status when `GatewayContext.otlp` is `None`; never 404s, so the
/// console can render one shape either way.
pub async fn status(axum::extract::State(state): axum::extract::State<crate::GatewayContext>) -> axum::Json<OtlpStatus> {
    match &state.otlp {
        Some(exporter) => axum::Json(exporter.status()),
        None => axum::Json(OtlpStatus {
            enabled: false,
            endpoint: None,
            header_names: Vec::new(),
            sample_rate: 1.0,
            queued: 0,
            dropped: 0,
            delivered: 0,
            failed: 0,
            last_error: None,
        }),
    }
}

/// `POST /api/v1/otlp/test` — a probe: sends one synthetic span and reports the
/// collector's verdict. This is the only path that waits for a collector; the
/// request path never does.
pub async fn test(
    axum::extract::State(state): axum::extract::State<crate::GatewayContext>,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let Some(exporter) = &state.otlp else {
        return Ok(axum::Json(json!({
            "ok": false,
            "delivered": false,
            "message": "OTLP export is not configured (set GATEWAY_OTLP_ENDPOINT)"
        })));
    };
    let body = encode_export_request_synthetic();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(EXPORT_TIMEOUT_SECS))
        .build()
        .map_err(|error| ApiError::storage(format!("OTLP_CLIENT_FAILED: {error}")))?;
    let mut request = client
        .post(&exporter.shared.config.endpoint)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body);
    for (name, value) in &exporter.shared.config.headers {
        request = request.header(name.as_str(), value.as_str());
    }
    match request.send().await {
        Ok(response) if response.status().is_success() => Ok(axum::Json(json!({
            "ok": true,
            "delivered": true,
            "message": format!("collector answered {}", response.status().as_u16())
        }))),
        Ok(response) => Ok(axum::Json(json!({
            "ok": false,
            "delivered": false,
            "message": format!("collector answered {}", response.status().as_u16())
        }))),
        Err(error) => Ok(axum::Json(json!({
            "ok": false,
            "delivered": false,
            "message": format!("send: {error}")
        }))),
    }
}

// ---------------------------------------------------------------------------
// OTLP/HTTP JSON encoding
// ---------------------------------------------------------------------------

/// The whole `ExportTraceServiceRequest` for a batch of finished requests.
pub fn encode_export_request<'a>(records: impl Iterator<Item = &'a RequestRecord>) -> String {
    let spans: Vec<serde_json::Value> = records.map(encode_span).collect();
    let body = json!({
        "resourceSpans": [{
            "resource": {
                "attributes": [
                    {"key": "service.name", "value": {"stringValue": SERVICE_NAME}},
                ]
            },
            "scopeSpans": [{
                "scope": {"name": "gateway-next", "version": env!("CARGO_PKG_VERSION")},
                "spans": spans
            }]
        }]
    });
    body.to_string()
}

/// One synthetic span for `POST /api/v1/otlp/test`.
pub fn encode_export_request_synthetic() -> String {
    let record = RequestRecord {
        id: "otlp_probe".into(),
        source_id: "probe".into(),
        model: "otlp-probe".into(),
        key_id: None,
        status: "success".into(),
        status_code: 200,
        error_code: None,
        stream: false,
        ttfb_ms: None,
        duration_ms: 1,
        usage: Default::default(),
        agent: Some("otlp-test".into()),
        purpose: None,
        cost_usd: None,
        created_at: now_ms(),
    };
    encode_export_request(std::iter::once(&record))
}

/// One request as an OTLP span.
///
/// - `traceId` = SHA-256 of the request id, first 16 bytes (OTLP's "W3C trace
///   id" is opaque to most collectors; deriving it from the request makes a
///   re-export of the same request idempotent).
/// - `spanId` = first 8 bytes of a second hash.
/// - `startTimeUnixNano` = `created_at` (ms) at the millisecond; `endTime` =
///   start + `duration_ms` — the wall clock only has millisecond precision, so
///   the tail is zeros.
/// - status: `STATUS_CODE_ERROR` for an `error` / `cancelled` verdict,
///   `STATUS_CODE_OK` for success; `message` carries the gateway's error code.
fn encode_span(record: &RequestRecord) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    let trace: [u8; 16] = Sha256::digest(record.id.as_bytes())[..16]
        .try_into()
        .expect("sha256 is 32 bytes");
    let mut span_hasher = Sha256::new();
    span_hasher.update(b"span:");
    span_hasher.update(record.id.as_bytes());
    let span: [u8; 8] = span_hasher.finalize()[..8]
        .try_into()
        .expect("sha256 is 32 bytes");

    let start_ms = record.created_at;
    let end_ms = start_ms.saturating_add(record.duration_ms);
    let start_nano = start_ms.saturating_mul(1_000_000);
    let end_nano = end_ms.saturating_mul(1_000_000);

    let mut attributes = vec![
        string_attr("gateway.request.id", &record.id),
        string_attr("gateway.model", &record.model),
        string_attr("gateway.source_id", &record.source_id),
        string_attr("gateway.status", &record.status),
        int_attr("gateway.status_code", i64::from(record.status_code)),
        bool_attr("gateway.stream", record.stream),
        int_attr("gateway.duration_ms", record.duration_ms as i64),
    ];
    if let Some(ttfb) = record.ttfb_ms {
        attributes.push(int_attr("gateway.ttfb_ms", ttfb as i64));
    }
    if let Some(error) = &record.error_code {
        attributes.push(string_attr("gateway.error_code", error));
    }
    if let Some(key) = &record.key_id {
        attributes.push(string_attr("gateway.key_id", key));
    }
    if let Some(agent) = &record.agent {
        attributes.push(string_attr("gateway.agent", agent));
    }
    if let Some(purpose) = &record.purpose {
        attributes.push(string_attr("gateway.purpose", purpose));
    }
    if let Some(input) = record.usage.input_tokens {
        attributes.push(int_attr("gateway.input_tokens", input as i64));
    }
    if let Some(output) = record.usage.output_tokens {
        attributes.push(int_attr("gateway.output_tokens", output as i64));
    }
    if let Some(total) = record.usage.total_tokens {
        attributes.push(int_attr("gateway.total_tokens", total as i64));
    }
    if let Some(cache_read) = record.usage.cache_read_tokens {
        attributes.push(int_attr("gateway.cache_read_tokens", cache_read as i64));
    }
    if let Some(cache_write) = record.usage.cache_write_tokens {
        attributes.push(int_attr("gateway.cache_write_tokens", cache_write as i64));
    }
    if let Some(reasoning) = record.usage.reasoning_tokens {
        attributes.push(int_attr("gateway.reasoning_tokens", reasoning as i64));
    }
    if let Some(cost) = record.cost_usd {
        attributes.push(double_attr("gateway.cost_usd", cost));
    }

    let failed = record.status != "success";
    let status = if failed {
        json!({
            "code": 2, // STATUS_CODE_ERROR
            "message": record.error_code.clone().unwrap_or_else(|| record.status.clone())
        })
    } else {
        json!({"code": 1}) // STATUS_CODE_OK
    };

    json!({
        "traceId": hex(&trace),
        "spanId": hex(&span),
        "name": SPAN_NAME,
        "kind": 3, // SPAN_KIND_CLIENT
        "startTimeUnixNano": start_nano.to_string(),
        "endTimeUnixNano": end_nano.to_string(),
        "attributes": attributes,
        "status": status
    })
}

fn string_attr(key: &str, value: &str) -> serde_json::Value {
    json!({"key": key, "value": {"stringValue": value}})
}
fn int_attr(key: &str, value: i64) -> serde_json::Value {
    // OTLP JSON allows a number or a decimal string for int64; a string avoids
    // the 2^53 f64 ceiling in collectors that parse with JSON numbers.
    json!({"key": key, "value": {"intValue": value.to_string()}})
}
fn double_attr(key: &str, value: f64) -> serde_json::Value {
    json!({"key": key, "value": {"doubleValue": value}})
}
fn bool_attr(key: &str, value: bool) -> serde_json::Value {
    json!({"key": key, "value": {"boolValue": value}})
}
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|gap| gap.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_domain::Usage;

    fn record(id: &str, status: &str, error: Option<&str>) -> RequestRecord {
        RequestRecord {
            id: id.into(),
            source_id: "pc_a".into(),
            model: "gpt-5".into(),
            key_id: Some("key_1".into()),
            status: status.into(),
            status_code: if status == "success" { 200 } else { 502 },
            error_code: error.map(str::to_string),
            stream: true,
            ttfb_ms: Some(120),
            duration_ms: 1_500,
            usage: Usage {
                input_tokens: Some(10),
                output_tokens: Some(20),
                total_tokens: Some(30),
                cache_read_tokens: Some(4),
                cache_write_tokens: None,
                prompt_includes_cache: true,
                reasoning_tokens: Some(6),
            },
            agent: Some("probe".into()),
            purpose: None,
            cost_usd: Some(0.0123),
            created_at: 1_700_000_000_000,
        }
    }

    #[test]
    fn one_request_becomes_one_otlp_span_with_the_allowlisted_metadata() {
        let record = record("req_1", "success", None);
        let payload: serde_json::Value =
            serde_json::from_str(&encode_export_request(std::iter::once(&record))).unwrap();
        let resource = &payload["resourceSpans"][0]["resource"]["attributes"];
        assert_eq!(resource[0]["value"]["stringValue"], "gateway-next");
        let spans = payload["resourceSpans"][0]["scopeSpans"][0]["spans"]
            .as_array()
            .unwrap();
        assert_eq!(spans.len(), 1);
        let span = &spans[0];
        assert_eq!(span["name"], "gateway.request");
        assert_eq!(span["traceId"].as_str().unwrap().len(), 32);
        assert_eq!(span["spanId"].as_str().unwrap().len(), 16);
        assert_eq!(span["startTimeUnixNano"], "1700000000000000000");
        assert_eq!(span["endTimeUnixNano"], "1700000001500000000");
        assert_eq!(span["status"]["code"], 1);

        let attr = |key: &str| {
            span["attributes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["key"] == key)
                .map(|entry| entry["value"].clone())
                .unwrap_or(serde_json::Value::Null)
        };
        assert_eq!(attr("gateway.request.id")["stringValue"], "req_1");
        assert_eq!(attr("gateway.model")["stringValue"], "gpt-5");
        assert_eq!(attr("gateway.source_id")["stringValue"], "pc_a");
        assert_eq!(attr("gateway.status")["stringValue"], "success");
        // int64 rides as a decimal string in OTLP JSON.
        assert_eq!(attr("gateway.status_code")["intValue"], "200");
        assert_eq!(attr("gateway.duration_ms")["intValue"], "1500");
        assert_eq!(attr("gateway.ttfb_ms")["intValue"], "120");
        assert_eq!(attr("gateway.input_tokens")["intValue"], "10");
        assert_eq!(attr("gateway.output_tokens")["intValue"], "20");
        assert_eq!(attr("gateway.reasoning_tokens")["intValue"], "6");
        assert_eq!(attr("gateway.cost_usd")["doubleValue"], 0.0123);
        // A key that was not set is absent, never an empty attribute.
        assert!(attr("gateway.error_code").is_null());
        // The prompt / response body never appears anywhere in the payload.
        let text = payload.to_string();
        assert!(!text.contains("messages"));
    }

    #[test]
    fn a_failed_request_carries_the_error_status_and_the_code() {
        let record = record("req_2", "error", Some("upstream_connection_failed"));
        let payload: serde_json::Value =
            serde_json::from_str(&encode_export_request(std::iter::once(&record))).unwrap();
        let span = &payload["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        assert_eq!(span["status"]["code"], 2);
        assert_eq!(span["status"]["message"], "upstream_connection_failed");
        let error_attr = span["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["key"] == "gateway.error_code")
            .unwrap();
        assert_eq!(error_attr["value"]["stringValue"], "upstream_connection_failed");
        assert_eq!(span["traceId"].as_str().unwrap().len(), 32);
    }

    #[test]
    fn the_trace_id_comes_from_the_request_id_so_a_reexport_is_stable() {
        let a: serde_json::Value =
            serde_json::from_str(&encode_export_request(std::iter::once(&record("req_same", "success", None)))).unwrap();
        let b: serde_json::Value =
            serde_json::from_str(&encode_export_request(std::iter::once(&record("req_same", "success", None)))).unwrap();
        let c: serde_json::Value =
            serde_json::from_str(&encode_export_request(std::iter::once(&record("req_other", "success", None)))).unwrap();
        let trace = |value: &serde_json::Value| {
            value["resourceSpans"][0]["scopeSpans"][0]["spans"][0]["traceId"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(trace(&a), trace(&b));
        assert_ne!(trace(&a), trace(&c));
    }

    #[test]
    fn a_batch_is_one_export_request_with_every_span_in_order() {
        let first = record("req_a", "success", None);
        let second = record("req_b", "error", Some("RATE_LIMITED"));
        let payload: serde_json::Value =
            serde_json::from_str(&encode_export_request([&first, &second].into_iter())).unwrap();
        let spans = payload["resourceSpans"][0]["scopeSpans"][0]["spans"]
            .as_array()
            .unwrap();
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0]["name"], "gateway.request");
        assert_eq!(spans[1]["status"]["message"], "RATE_LIMITED");
    }

    #[test]
    fn the_sample_rate_is_a_stable_cut_over_the_request_id() {
        let config = OtlpConfig::new("http://collector:4318/v1/traces".into(), vec![], 0.5).unwrap();
        let ids: Vec<String> = (0..200).map(|index| format!("req_{index}")).collect();
        let exported = ids.iter().filter(|id| config.sample(id)).count();
        // 200 ids at 0.5: an even hash lands near 100; the bound only fails on a
        // broken hash, not on a normal distribution.
        assert!(
            (60..=140).contains(&exported),
            "expected ~100 of 200, got {exported}"
        );
        // The same id is always on the same side.
        for id in &ids {
            assert_eq!(config.sample(id), config.sample(id));
        }
        assert!(OtlpConfig::new("http://c".into(), vec![], 1.0)
            .unwrap()
            .sample("anything"));
        assert!(!OtlpConfig::new("http://c".into(), vec![], 0.0)
            .unwrap()
            .sample("anything"));
    }

    #[test]
    fn configuration_rejects_a_non_http_endpoint_and_a_bad_sample() {
        assert!(OtlpConfig::new("collector:4318".into(), vec![], 1.0).is_err());
        assert!(OtlpConfig::new("ftp://collector/v1/traces".into(), vec![], 1.0).is_err());
        assert!(OtlpConfig::new("http://collector".into(), vec![], 1.5).is_err());
        assert!(OtlpConfig::new("http://collector".into(), vec![], -0.1).is_err());
        assert!(OtlpConfig::new(
            "http://collector".into(),
            vec![("bad name".into(), "x".into())],
            1.0
        )
        .is_err());
        assert!(OtlpConfig::new(
            "http://collector".into(),
            vec![("authorization".into(), "Bearer a=b=c".into())],
            1.0
        )
        .is_ok());
    }

    #[test]
    fn headers_are_parsed_at_the_first_equals_sign() {
        let parsed = parse_headers("Authorization=Bearer a=b=c, X-Org = 42 ,broken, =x");
        assert_eq!(
            parsed,
            vec![
                ("Authorization".into(), "Bearer a=b=c".into()),
                ("X-Org".into(), "42".into()),
            ]
        );
    }

    #[tokio::test]
    async fn the_exporter_never_blocks_and_a_full_queue_drops_the_oldest() {
        let config = OtlpConfig::new("http://127.0.0.1:9/v1/traces".into(), vec![], 1.0).unwrap();
        let exporter = OtlpExporter::spawn(config);
        // Fill past the bound without any collector listening: nothing blocks.
        for index in 0..(QUEUE_CAPACITY + 20) {
            exporter.enqueue(&record(&format!("req_{index}"), "success", None));
        }
        let status = exporter.status();
        assert!(status.queued >= (QUEUE_CAPACITY + 20) as u64);
        assert!(status.dropped > 0, "{status:?}");
    }
}
