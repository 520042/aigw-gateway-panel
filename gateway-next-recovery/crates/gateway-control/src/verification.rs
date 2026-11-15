//! Durable, explicitly queued model verification. Reading state never probes upstreams.
use crate::{sources, ApiError, GatewayContext};
use axum::{
    extract::{rejection::JsonRejection, Path, State},
    Json,
};
use futures_util::StreamExt;
use gateway_domain::{
    new_id, now_ms, CanonicalRequest, ChatMessage, ModelCheck, RequestRecord, Usage,
    VerificationBatch, VerificationJob, VerificationRequest, VerificationState,
};
use gateway_relay::{inspect_chat_json, usage_from_openai};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::{sync::watch, task::JoinHandle};

const POLL: Duration = Duration::from_millis(200);
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const BODY_LIMIT: usize = 1024 * 1024;

pub struct VerificationRunner {
    shutdown: watch::Sender<bool>,
    workers: Vec<JoinHandle<()>>,
}
impl VerificationRunner {
    pub fn start(state: GatewayContext) -> Result<Self, ApiError> {
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| ApiError::new(500, "VERIFICATION_RUNTIME_UNAVAILABLE"))?;
        state
            .store
            .interrupt_verification()
            .map_err(ApiError::storage)?;
        let (shutdown, receiver) = watch::channel(false);
        let workers = (0..2)
            .map(|_| runtime.spawn(worker(state.clone(), receiver.clone())))
            .collect();
        Ok(Self { shutdown, workers })
    }
    pub async fn stop(mut self) {
        let _ = self.shutdown.send(true);
        for worker in self.workers.drain(..) {
            let _ = worker.await;
        }
    }
}
impl Drop for VerificationRunner {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
    }
}

async fn worker(state: GatewayContext, mut shutdown: watch::Receiver<bool>) {
    // A failing store must be visible, but a long outage would otherwise spam
    // the log once per poll tick, so only the first error in a row is printed.
    let mut last_claim_failed = false;
    loop {
        if *shutdown.borrow() {
            return;
        }
        match state.store.claim_verification_job() {
            Ok(Some(job)) => {
                last_claim_failed = false;
                run_job(&state, job, &mut shutdown).await;
            }
            Ok(None) => {
                last_claim_failed = false;
                tokio::select! {
                    _ = shutdown.changed() => return,
                    _ = tokio::time::sleep(POLL) => {}
                }
            }
            Err(error) => {
                if !last_claim_failed {
                    eprintln!("verification_claim_failed error={error}");
                }
                last_claim_failed = true;
                tokio::select! {
                    _ = shutdown.changed() => return,
                    _ = tokio::time::sleep(POLL) => {}
                }
            }
        }
    }
}

struct Journal {
    state: GatewayContext,
    record: RequestRecord,
    started: Instant,
    finished: bool,
}
impl Journal {
    fn new(state: &GatewayContext, job: &VerificationJob) -> Self {
        Self {
            state: state.clone(),
            started: Instant::now(),
            finished: false,
            record: RequestRecord {
                id: new_id("req_"),
                source_id: job.source_id.clone(),
                model: job.model.clone(),
                // Probe traffic is issued by the gateway itself, not a client key.
                key_id: None,
                status: "running".into(),
                status_code: 200,
                error_code: None,
                stream: false,
                ttfb_ms: None,
                duration_ms: 0,
                usage: Usage::default(),
                created_at: now_ms(),
            },
        }
    }
    fn finish(&mut self, status: &str, http: u16, code: Option<&str>) {
        self.record.status = status.into();
        self.record.status_code = http;
        self.record.error_code = code.map(str::to_owned);
        self.record.duration_ms = self.started.elapsed().as_millis() as u64;
        if let Err(error) = self.state.store.record(&self.record) {
            eprintln!(
                "verification_record_persist_failed id={} error={error}",
                self.record.id
            );
        }
        self.finished = true;
    }
}
impl Drop for Journal {
    fn drop(&mut self) {
        if !self.finished {
            self.finish("cancelled", 499, Some("verification_cancelled"));
        }
    }
}

struct Outcome {
    status: &'static str,
    http: u16,
    code: Option<String>,
    usage: Usage,
}
impl Outcome {
    fn error(http: u16, code: &str) -> Self {
        let status = match code {
            "upstream_authentication_failed"
            | "upstream_quota_exceeded"
            | "source_secret_missing"
            | "source_secret_invalid" => "unavailable",
            "upstream_request_rejected" if http == 404 => "unavailable",
            _ => "inconclusive",
        };
        Self {
            status,
            http,
            code: Some(code.into()),
            usage: Usage::default(),
        }
    }
    fn pause_batch(&self) -> bool {
        matches!(
            self.code.as_deref(),
            Some(
                "upstream_authentication_failed"
                    | "upstream_quota_exceeded"
                    | "source_secret_missing"
                    | "source_secret_invalid"
            )
        )
    }
}

async fn run_job(
    state: &GatewayContext,
    job: VerificationJob,
    shutdown: &mut watch::Receiver<bool>,
) {
    let mut journal = Journal::new(state, &job);
    // Configuration and encrypted credential are one atomic snapshot, never a second source lookup.
    let snapshot = match state.store.probe_source(&job.source_id) {
        Ok(Some(snapshot))
            if snapshot.revision == job.revision
                && snapshot.record.source.enabled
                && snapshot.record.source.models.contains(&job.model) =>
        {
            snapshot
        }
        _ => {
            retire_obsolete(state, &job, &journal);
            return;
        }
    };
    if !state.store.verification_job_current(&job).unwrap_or(false) {
        retire_obsolete(state, &job, &journal);
        return;
    }
    let secret = match crate::subscriptions::resolve_credential(state, &snapshot.record).await {
        Ok(secret) => secret,
        Err(_) => {
            finish_job(
                state,
                &job,
                &mut journal,
                Outcome::error(503, "verification_credential_unavailable"),
            )
            .await;
            return;
        }
    };
    // A streaming-only upstream rejects non-streaming requests outright, so the
    // probe must match what the source actually accepts; the adapter declares
    // that difference rather than the host guessing.
    let streaming_only = sources::runnable_plugin(state, &snapshot.record.source.plugin_id, 503)
        .map(|descriptor| descriptor.capabilities.streaming_only)
        .unwrap_or(false);
    let request = CanonicalRequest {
        model: job.model.clone(),
        messages: vec![ChatMessage {
            role: "user".into(),
            content: "Reply OK.".into(),
            ..Default::default()
        }],
        stream: streaming_only,
        max_tokens: Some(8),
        temperature: None,
        ..Default::default()
    };
    // Last synchronous check immediately before polling the transport future.
    if *shutdown.borrow() {
        let _ = state
            .store
            .cancel_verification(&job.source_id, Some(&job.batch_id));
        return;
    }
    if !state.store.verification_job_current(&job).unwrap_or(false) {
        retire_obsolete(state, &job, &journal);
        return;
    }
    let future = probe(state, &snapshot.record.source, &request, secret.as_deref());
    tokio::pin!(future);
    let deadline = tokio::time::sleep(PROBE_TIMEOUT);
    tokio::pin!(deadline);
    let mut poll = tokio::time::interval(POLL);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let outcome = loop {
        tokio::select! {
            biased;
            _ = shutdown.changed() => {
                let _ = state.store.cancel_verification(&job.source_id, Some(&job.batch_id)); return;
            }
            _ = poll.tick() => {
                if !state.store.verification_job_current(&job).unwrap_or(false) {
                    retire_obsolete(state, &job, &journal); return;
                }
            }
            _ = &mut deadline => break Outcome::error(504, "upstream_timeout"),
            result = &mut future => break result,
        }
    };
    finish_job(state, &job, &mut journal, outcome).await;
}
fn check(
    job: &VerificationJob,
    journal: &Journal,
    status: &str,
    code: Option<String>,
) -> ModelCheck {
    ModelCheck {
        source_id: job.source_id.clone(),
        model: job.model.clone(),
        revision: job.revision,
        status: status.into(),
        checked_at: now_ms(),
        duration_ms: journal.started.elapsed().as_millis() as u64,
        request_id: journal.record.id.clone(),
        error_code: code,
    }
}
fn retire_obsolete(state: &GatewayContext, job: &VerificationJob, journal: &Journal) {
    // Completion atomically retires a no-longer-current running job without writing a check.
    // A storage failure here would leave the job stuck in `running` forever, which
    // blocks its source from ever being probed again, so it must be visible.
    if state
        .store
        .complete_verification_job(
            job,
            &check(
                job,
                journal,
                "inconclusive",
                Some("verification_cancelled".into()),
            ),
        )
        .is_err()
    {
        eprintln!(
            "verification_retire_failed job={} source={}",
            job.id, job.source_id
        );
    }
}
async fn finish_job(
    state: &GatewayContext,
    job: &VerificationJob,
    journal: &mut Journal,
    outcome: Outcome,
) {
    // The completion write is the job's only exit from `running`: a storage
    // failure here must not be mislabelled as "cancelled" while the row stays
    // running forever (it would occupy worker slots indefinitely). Retry a
    // bounded number of times, then finish as a storage failure. The upstream
    // is never re-queried to repair the queue; the storage lease reclaims it.
    let mut applied = false;
    let mut superseded = false;
    for attempt in 0..3u32 {
        match state.store.complete_verification_job(
            job,
            &check(job, journal, outcome.status, outcome.code.clone()),
        ) {
            Ok(true) => {
                applied = true;
                break;
            }
            // Superseded by a newer configuration: no retry can change that,
            // and it is a normal cancellation, not a storage failure.
            Ok(false) => {
                superseded = true;
                break;
            }
            Err(error) => {
                eprintln!(
                    "verification_completion_failed attempt={} job={} error={error}",
                    attempt + 1,
                    job.id
                );
                tokio::time::sleep(Duration::from_millis(100 * u64::from(attempt + 1))).await;
            }
        }
    }
    if superseded {
        journal.finish("cancelled", 499, Some("verification_cancelled"));
        return;
    }
    if !applied {
        journal.finish("error", 500, Some("verification_completion_failed"));
        return;
    }
    if outcome.pause_batch()
        && state
            .store
            .cancel_verification(&job.source_id, Some(&job.batch_id))
            .is_err()
    {
        // The batch would keep probing a source we already know is unusable.
        eprintln!(
            "verification_pause_failed batch={} source={}",
            job.batch_id, job.source_id
        );
    }
    journal.record.usage = outcome.usage;
    journal.finish(
        if outcome.status == "available" {
            "success"
        } else {
            "error"
        },
        outcome.http,
        outcome.code.as_deref(),
    );
}
async fn probe(
    state: &GatewayContext,
    source: &gateway_domain::Source,
    request: &CanonicalRequest,
    secret: Option<&str>,
) -> Outcome {
    // Verification must use the same adapter profile as real traffic, otherwise a
    // model can verify green through one path and fail on another.
    if let Err(error) = sources::validate_chat(state, source, request) {
        return Outcome::error(error.status.as_u16(), &error.body.error.code);
    }
    let profile = match sources::transport_profile(state, source) {
        Ok(profile) => profile,
        Err(error) => return Outcome::error(error.status.as_u16(), &error.body.error.code),
    };
    let response = match state
        .relay
        .send_with_profile(source, request, secret, &profile)
        .await
    {
        Ok(response) => response,
        Err(error) => return Outcome::error(error.status, &error.code),
    };
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let is_sse = mime
        .split(';')
        .next()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("text/event-stream"));
    if !is_sse
        && !mime
            .split(';')
            .next()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
    {
        return Outcome::error(502, "upstream_invalid_content_type");
    }
    if response
        .content_length()
        .is_some_and(|n| n > BODY_LIMIT as u64)
    {
        return Outcome::error(502, "upstream_response_too_large");
    }
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    // For a streaming probe, stop as soon as one complete SSE event (terminated
    // by a blank line) has arrived: that is enough to judge the model, and
    // waiting for the whole generation would hold the worker slot. Breaking on
    // "buffer is non-empty" would risk parsing a half-received frame.
    let mut complete_event = false;
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(_) => return Outcome::error(502, "upstream_read_failed"),
        };
        if chunk.len() > BODY_LIMIT.saturating_sub(body.len()) {
            return Outcome::error(502, "upstream_response_too_large");
        }
        body.extend_from_slice(&chunk);
        if is_sse && String::from_utf8_lossy(&body).contains("\n\n") {
            complete_event = true;
            break;
        }
    }
    let _ = complete_event;
    if is_sse {
        // A streaming-only upstream: a frame with assistant content and a real
        // finish_reason (or at least text) is the availability proof.
        let text = String::from_utf8_lossy(&body);
        let mut saw_text = false;
        let mut saw_finish = false;
        let mut first_error: Option<(u16, String)> = None;
        for line in text.lines() {
            let Some(frame) = line.strip_prefix("data:") else {
                continue;
            };
            let frame = frame.trim();
            if frame == "[DONE]" {
                break;
            }
            let Ok(value) = serde_json::from_str::<Value>(frame) else {
                return Outcome::error(502, "upstream_invalid_response");
            };
            if let Err(error) = inspect_chat_json(&value) {
                first_error.get_or_insert((error.status, error.code.clone()));
                continue;
            }
            if let Some(choices) = value.get("choices").and_then(Value::as_array) {
                for choice in choices {
                    if let Some(delta) = choice.get("delta") {
                        if delta
                            .get("content")
                            .and_then(Value::as_str)
                            .is_some_and(|t| {
                                t.chars().any(|c| !c.is_whitespace() && !c.is_control())
                            })
                        {
                            saw_text = true;
                        }
                    }
                    if choice
                        .get("finish_reason")
                        .and_then(Value::as_str)
                        .is_some_and(|r| !r.is_empty())
                    {
                        saw_finish = true;
                    }
                }
            }
        }
        if let Some((status, code)) = first_error {
            return Outcome::error(status, &code);
        }
        if !saw_text && !saw_finish {
            return Outcome::error(502, "upstream_invalid_response");
        }
        return Outcome {
            status: "available",
            http: 200,
            code: None,
            usage: Usage::default(),
        };
    }
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => return Outcome::error(502, "upstream_invalid_response"),
    };
    if let Err(error) = inspect_chat_json(&value) {
        return Outcome::error(error.status, &error.code);
    }
    let valid = value
        .get("choices")
        .and_then(Value::as_array)
        .is_some_and(|choices| {
            !choices.is_empty()
                && choices.iter().all(|choice| {
                    choice.get("message").is_some_and(|message| {
                        message.get("role").and_then(Value::as_str) == Some("assistant")
                            && message
                                .get("content")
                                .and_then(Value::as_str)
                                .is_some_and(|text| {
                                    text.chars()
                                        .any(|ch| !ch.is_whitespace() && !ch.is_control())
                                })
                    })
                })
        });
    if !valid {
        return Outcome::error(502, "upstream_invalid_response");
    }
    Outcome {
        status: "available",
        http: 200,
        code: None,
        usage: usage_from_openai(&value),
    }
}

pub async fn state(
    State(ctx): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<Json<VerificationState>, ApiError> {
    require_source(&ctx, &id)?;
    Ok(Json(
        ctx.store
            .verification_state(&id)
            .map_err(ApiError::storage)?,
    ))
}
pub async fn enqueue(
    State(ctx): State<GatewayContext>,
    Path(id): Path<String>,
    body: Result<Json<VerificationRequest>, JsonRejection>,
) -> Result<Json<Option<VerificationBatch>>, ApiError> {
    let Json(input) = body.map_err(|_| ApiError::new(400, "INVALID_VERIFICATION_REQUEST"))?;
    Ok(Json(enqueue_manual(&ctx, &id, &input.models)?))
}

pub struct StopVerificationInput {
    pub batch_id: Option<String>,
}
impl StopVerificationInput {
    fn parse(value: Value) -> Result<Self, ApiError> {
        let invalid = || ApiError::new(400, "INVALID_VERIFICATION_REQUEST");
        let object = value.as_object().ok_or_else(invalid)?;
        if object.keys().any(|key| key != "batch_id") {
            return Err(invalid());
        }
        let batch_id = match object.get("batch_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) if !id.is_empty() && id.len() <= 200 => Some(id.clone()),
            _ => return Err(invalid()),
        };
        Ok(Self { batch_id })
    }
}
pub async fn stop(
    State(ctx): State<GatewayContext>,
    Path(id): Path<String>,
    body: Result<Json<Value>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = body.map_err(|_| ApiError::new(400, "INVALID_VERIFICATION_REQUEST"))?;
    let input = StopVerificationInput::parse(value)?;
    require_source(&ctx, &id)?;
    let cancelled = ctx
        .store
        .cancel_verification(&id, input.batch_id.as_deref())
        .map_err(ApiError::storage)?;
    Ok(Json(json!({"cancelled":cancelled})))
}
fn require_source(ctx: &GatewayContext, id: &str) -> Result<gateway_domain::ProbeSource, ApiError> {
    ctx.store
        .probe_source(id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))
}
fn enqueue_manual(
    ctx: &GatewayContext,
    id: &str,
    models: &[String],
) -> Result<Option<VerificationBatch>, ApiError> {
    let snapshot = require_source(ctx, id)?;
    if !snapshot.record.source.enabled {
        return Err(ApiError::new(409, "SOURCE_DISABLED"));
    }
    if models.is_empty()
        || models.len() > 20
        || models.iter().enumerate().any(|(i, model)| {
            !snapshot.record.source.models.contains(model) || models[..i].contains(model)
        })
    {
        return Err(ApiError::new(400, "INVALID_VERIFICATION_MODELS"));
    }
    let descriptor = sources::runnable_plugin(ctx, &snapshot.record.source.plugin_id, 503)?;
    if models
        .iter()
        .any(|model| !descriptor.model_policy.allows(model))
    {
        return Err(ApiError::new(400, "PLUGIN_MODEL_NOT_ALLOWED"));
    }
    sources::transport_profile(ctx, &snapshot.record.source)?;
    ctx.store
        .enqueue_verification(id, snapshot.revision, models, "manual", false)
        .map_err(|_| ApiError::new(409, "VERIFICATION_QUEUE_UNAVAILABLE"))
}

pub async fn test_model(ctx: GatewayContext, id: String, model: String) -> Result<Value, ApiError> {
    let batch = enqueue_manual(&ctx, &id, std::slice::from_ref(&model))?;
    let snapshot = ctx
        .store
        .verification_state(&id)
        .map_err(ApiError::storage)?;
    let job = batch
        .as_ref()
        .and_then(|b| b.jobs.first())
        .or_else(|| {
            snapshot.batches.iter().flat_map(|b| &b.jobs).find(|j| {
                j.model == model
                    && j.revision == snapshot.revision
                    && matches!(j.status.as_str(), "queued" | "running")
            })
        })
        .cloned()
        .ok_or_else(|| ApiError::new(409, "VERIFICATION_NOT_QUEUED"))?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(35);
    loop {
        let current = ctx
            .store
            .verification_state(&id)
            .map_err(ApiError::storage)?;
        if let Some(done) = current
            .batches
            .iter()
            .flat_map(|b| &b.jobs)
            .find(|j| j.id == job.id)
        {
            if !matches!(done.status.as_str(), "queued" | "running") {
                let applied = current.checks.iter().any(|c| {
                    c.model == model
                        && c.revision == current.revision
                        && Some(c.request_id.as_str()) == done.request_id.as_deref()
                });
                return Ok(
                    json!({"status":done.status,"model":model,"request_id":done.request_id,
                    "applied":applied}),
                );
            }
        }
        if tokio::time::Instant::now() >= deadline {
            if batch.is_some() {
                let _ = ctx.store.cancel_verification(&id, Some(&job.batch_id));
            }
            return Err(ApiError::new(504, "VERIFICATION_WAIT_TIMEOUT"));
        }
        tokio::time::sleep(POLL).await;
    }
}
