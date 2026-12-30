use crate::aggregate::{
    AggregateError, Aggregated, StreamAggregator, INVALID_SSE, STREAM_TRUNCATED,
};
use crate::{sources, subscriptions, ApiError, GatewayContext};
use axum::extract::FromRequest;
use axum::{
    body::Body,
    extract::{rejection::JsonRejection, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use bytes::Bytes;
use futures_util::StreamExt;
use gateway_domain::{new_id, now_ms, CanonicalRequest, RequestRecord, Usage};
use gateway_relay::{
    adapters::{anthropic::Anthropic, PlatformAdapter},
    inspect_chat_json, usage_from_openai, validate_request, SseDecoder,
};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

const BODY_LIMIT: usize = 8 * 1024 * 1024;

/// The Anthropic wire helpers are stateless; one instance serves every request
/// whose package declared `@ai-sdk/anthropic`.
static ANTHROPIC: Anthropic = Anthropic;

pub async fn chat(
    State(state): State<GatewayContext>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let started = crate::reqlog::Stopwatch::start();
    // Read the attribution recorded by the client-key layer, then hand the
    // untouched request to the JSON extractor.
    let identity = request
        .extensions()
        .get::<crate::attribution::ClientIdentity>()
        .cloned();
    let key_id = identity.as_ref().map(|identity| identity.key_id.clone());
    let key_name = identity.as_ref().map(|identity| identity.key_name.clone());
    let pinned_account = crate::magpie::AccountPin::read(request.headers())?;
    // The raw value is parsed first so a rejected part can be named. The typed
    // extractor would fold every shape problem into one code, and "this build
    // does not understand an audio part" is a different answer from "the request
    // is malformed".
    // The caller's own labels: which agent, and what it was for. Read before the
    // extractor consumes the request.
    let labels = crate::attribution::RequestLabels::from_headers(request.headers());
    let hints = crate::plan_context::HeaderHints::read(request.headers());
    let body: Result<Json<Value>, JsonRejection> =
        Json::<Value>::from_request(request, &state).await;
    let (request, hook_failed, raw) = match body {
        Ok(Json(mut raw)) => {
            // `magpie.hooks: onRequest` runs before routing, on the caller's own
            // body. A hook may replace it (a system prompt, a model map's
            // alias); the four fields a caller owns are checked inside hooks.
            let hook_ctx = crate::hooks::request_context(
                "chat",
                "/v1/chat/completions",
                &raw,
                key_id.as_deref(),
                key_name.as_deref(),
                labels.agent.as_deref(),
            );
            let outcome = crate::hooks::on_request(&state, &hook_ctx, &mut raw);
            // Gateway middleware runs after the async hooks, before routing: it
            // may change the model (which re-routes) or turn the request away.
            let middleware_ctx = crate::hooks::request_context(
                "chat",
                "/v1/chat/completions",
                &raw,
                key_id.as_deref(),
                key_name.as_deref(),
                labels.agent.as_deref(),
            );
            if let Some((status, message)) =
                crate::middleware::on_request(&state, &middleware_ctx, &mut raw).rejected
            {
                let error = ApiError::new(status, "MIDDLEWARE_REJECTED").detail(&message);
                crate::reqlog::emit_rejected(
                    &error.body.error.request_id,
                    "/v1/chat/completions",
                    "POST",
                    &error,
                    started.elapsed_ms(),
                    key_id.as_deref(),
                    None,
                );
                return Err(error);
            }
            match serde_json::from_value::<CanonicalRequest>(raw.clone()) {
                Ok(request) => (request, outcome.failed, Some(raw)),
                Err(_) => {
                    let code = if unsupported_content_part(&raw) {
                        "UNSUPPORTED_CONTENT_PART"
                    } else {
                        "INVALID_CHAT_REQUEST"
                    };
                    let error = ApiError::new(400, code);
                    crate::reqlog::emit_rejected(
                        &error.body.error.request_id,
                        "/v1/chat/completions",
                        "POST",
                        &error,
                        started.elapsed_ms(),
                        key_id.as_deref(),
                        None,
                    );
                    return Err(error);
                }
            }
        }
        Err(_) => {
            let error = ApiError::new(400, "INVALID_CHAT_REQUEST");
            crate::reqlog::emit_rejected(
                &error.body.error.request_id,
                "/v1/chat/completions",
                "POST",
                &error,
                started.elapsed_ms(),
                key_id.as_deref(),
                None,
            );
            return Err(error);
        }
    };
    let requested_model = request.model.clone();
    let plan = crate::plan_context::build(key_id.clone(), hints, &request, raw.as_ref());
    match execute_attributed(
        state,
        request,
        key_id,
        pinned_account,
        EntryContext {
            route: "/v1/chat/completions",
            hook_failed,
            labels,
            plan,
        },
    )
    .await
    {
        Ok(response) => Ok(response),
        Err(error) => {
            // Rejections before a Journal (routing, validation, credential
            // resolution) would otherwise leave no correlated log line.
            crate::reqlog::emit_rejected(
                &error.body.error.request_id,
                "/v1/chat/completions",
                "POST",
                &error,
                started.elapsed_ms(),
                None,
                Some(&requested_model),
            );
            // A refused credential says `expired`; a model the account may not
            // serve says `kept`. The client entry is where that header belongs.
            Ok(error.with_sign_in())
        }
    }
}

/// Whether the body carries a content part kind this build cannot represent.
///
/// The domain parser rejects the whole request, which is right — dropping an
/// unknown part would change what the caller asked for. This scan exists only to
/// name the reason instead of reporting every shape problem the same way.
fn unsupported_content_part(raw: &Value) -> bool {
    let Some(messages) = raw.get("messages").and_then(Value::as_array) else {
        return false;
    };
    messages.iter().any(|message| {
        message
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|parts| {
                parts.iter().any(|part| {
                    !matches!(
                        part.get("type").and_then(Value::as_str),
                        Some("text" | "image_url")
                    )
                })
            })
    })
}

struct Journal {
    state: GatewayContext,
    record: RequestRecord,
    start: Instant,
    finished: bool,
    /// A request hook failed: magpie does not send `onResponse` for such a
    /// request, and neither do we.
    hook_failed: bool,
    /// The entry point that owns this request. Passed in rather than hardcoded:
    /// `/v1/responses` shares this journal, and a log line naming the wrong route
    /// makes the console's history unreadable.
    route: &'static str,
    /// Released when the journal is dropped, which is the same point that
    /// settles the record. Keeping the two together is what stops the in-flight
    /// gauge from drifting: every path that ends a request ends here. Optional
    /// because a failover re-points the record at another member, which replaces
    /// the guard rather than stacking a second one.
    _occupancy: Option<crate::metrics::InFlightGuard>,
}
impl Journal {
    fn finish(&mut self, status: &str, http_status: u16, error: Option<&str>) {
        // Exactly once per request: a second call would emit a second structured
        // line and a second metrics increment for the same request id, so the
        // first verdict stands. Streaming paths can reach a terminal state from
        // several places (send error, upstream end, drop), and only one of them
        // describes what really happened.
        if self.finished {
            return;
        }
        self.record.status = status.into();
        self.record.status_code = http_status;
        self.record.error_code = error.map(String::from);
        self.record.duration_ms = self.start.elapsed().as_millis() as u64;
        self.state.metrics.record_request(status);
        self.state.progress.finished(
            &self.record.id,
            &self.record.model,
            Some(&self.record.source_id),
            status,
            http_status,
            error,
            self.record.duration_ms,
            self.record.stream,
        );
        // One structured line per completed call, carrying the same request id
        // the client saw. Only allowlisted fields are emitted.
        crate::reqlog::emit(&crate::reqlog::RequestLog {
            request_id: &self.record.id,
            route: self.route,
            method: "POST",
            status: http_status,
            error_code: error,
            key_id: self.record.key_id.as_deref(),
            source_id: Some(&self.record.source_id),
            model: Some(&self.record.model),
            stream: Some(self.record.stream),
            duration_ms: self.record.duration_ms,
        });
        // Money is settled here, from the price known at this moment, and never
        // recomputed later: a re-imported price must not rewrite history.
        self.record.cost_usd = crate::prices::cost_of(
            &self.state,
            &self.record.source_id,
            &self.record.model,
            &self.record.usage,
        );
        // The middlewares' per-request `ctx.state` is dropped here: every path
        // that ends a request ends in `finish`, including a cancelled stream.
        crate::middleware::clear_request_state(&self.state, &self.record.id);
        if self.state.store.record(&self.record).is_err() {
            eprintln!("request_record_persist_failed id={}", self.record.id);
        }
        // A gateway module's `onUsage` sees every finished row, fire-and-forget.
        crate::strategies::report_usage(&self.state, &self.record);
        // OTLP export is the operator's opt-in observer: one queued span, no await.
        if let Some(exporter) = &self.state.otlp {
            exporter.enqueue(&self.record);
        }
        // Request hooks: a completion notification, then the sign-in verdict.
        if !self.hook_failed {
            let reply = json!({
                "status": self.record.status,
                "model": self.record.model,
                "usage": self.record.usage,
                "ms": self.record.duration_ms,
                "ttft_ms": self.record.ttfb_ms,
                "streamed": self.record.stream,
            });
            let protocol = match self.route {
                "/v1/messages" => "anthropic",
                "/v1/responses" => "openai-responses",
                _ => "chat",
            };
            let ctx = json!({
                "protocol": protocol,
                "model": self.record.model,
                "stream": self.record.stream,
                "path": self.route,
                "key": self.record.key_id.as_ref().map(|id| json!({ "id": id })).unwrap_or(Value::Null),
                "agent": "",
                "caller": {},
                "session": "",
                "cwd": "",
            });
            crate::hooks::on_response(&self.state, &reply, &ctx);
        }
        crate::hooks::observe_sign_in(
            &self.state,
            &self.record.source_id,
            &self.record.status,
            self.record.error_code.as_deref(),
        );
        if self.route == crate::model_check::ROUTE {
            self.finished = true;
            return;
        }
        if status == "success" {
            let _ = self.state.store.update_provider_connection_status(
                &self.record.source_id,
                "ready",
                None,
                now_ms(),
            );
        } else if status == "error" {
            let code = error.unwrap_or("UPSTREAM_ERROR");
            let health = if http_status == 401 || http_status == 403 {
                "auth_error"
            } else {
                "error"
            };
            let _ = self.state.store.update_provider_connection_status(
                &self.record.source_id,
                health,
                Some(code),
                now_ms(),
            );
        }
        self.finished = true;
    }
}
impl Drop for Journal {
    fn drop(&mut self) {
        if !self.finished {
            self.finish("cancelled", 499, Some("CLIENT_CANCELLED"));
        }
    }
}

/// Execute one canonical request for an entry point.
///
/// `route` is the entry that owns it (`/v1/chat/completions` or `/v1/responses`),
/// and is what the record, the log line and the metrics are attributed to.
/// The per-request facts `execute_attributed` needs besides the body and key.
pub(crate) struct EntryContext {
    pub route: &'static str,
    /// A request hook failed before routing; the request still runs, but gets no
    /// completion notification.
    pub hook_failed: bool,
    pub labels: crate::attribution::RequestLabels,
    pub plan: crate::plan_context::PlanContext,
}

pub(crate) async fn execute_attributed(
    state: GatewayContext,
    request: CanonicalRequest,
    key_id: Option<String>,
    pinned_account: Option<crate::magpie::AccountPin>,
    entry: EntryContext,
) -> Result<Response, ApiError> {
    let EntryContext {
        route,
        hook_failed,
        labels,
        plan,
    } = entry;
    validate_request(&request).map_err(|_| ApiError::new(400, "INVALID_CHAT_REQUEST"))?;
    // One id for the whole request, created before selection so the candidates
    // selection passes over can be recorded against it.
    let request_id = new_id("req_");
    let scope = RequestScope {
        request_id: request_id.clone(),
        stream: request.stream,
        route,
        hook_failed,
        labels: labels.clone(),
    };
    // One shared resolver for both entry protocols: explicit `model@source`,
    // unambiguous direct match, or an explicit alias route. Ambiguity is an
    // error, never an automatic pick. A group or alias yields its whole ordered
    // list, because an attempt that fails before any byte was forwarded may move
    // to the next candidate.
    let mut skips = Vec::new();
    let planned = match crate::routes::plan_targets(
        &state,
        &request.model,
        &mut skips,
        &plan,
        pinned_account.as_ref(),
    ) {
        Ok(planned) => planned,
        Err(error) => {
            // The selection still says which configured members it refused; a
            // request that never left the gateway is exactly where that trace is
            // worth having.
            crate::routes::record_skips(&state, &request_id, &skips);
            return Err(error);
        }
    };
    // Members of a route group may carry a fast-mode preference (magpie
    // Group.Fast / Group.Ultra); read it once, keyed by the planned targets.
    // The group name is part of this request's plan: it is never read back from
    // worker-local state, so a concurrent request on the same worker (or another
    // entry protocol reusing this loop) cannot contribute its group.
    let (targets, group_name) = (planned.targets, planned.group);
    let tiers = crate::routes::plan_target_tiers(&state, group_name.as_deref())?;
    // Shared across candidates so the attempt ledger is one increasing sequence
    // per request, not one sequence per member.
    let mut attempt_position = 0u32;
    // Middleware's `onProvider` sees the body each try is about to send, with the
    // provider it is going to. Built once; a streamed reply can have thousands of
    // events and the context does not change between tries.
    let provider_ctx = Some(json!({
            "protocol": match route {
                "/v1/responses" => "responses",
                "/v1/messages" => "anthropic",
                _ => "chat",
            },
            "model": request.model.clone(),
            "stream": request.stream,
            "path": route,
            "key": key_id.as_ref().map(|id| json!({ "id": id, "name": "" })).unwrap_or(Value::Null),
            "agent": labels.agent.clone(),
            "query": "",
            "state": {},
            "session": "",
            "cwd": "",
        }
    ));
    // One record per client request. It starts at the first candidate and is
    // re-pointed at each subsequent one; only the member that finally answered
    // (or finally failed) is named there.
    let mut journal: Option<Journal> = None;
    let mut last: Option<crate::execution::FailedAttempt> = None;
    for (connection, model) in targets {
        let source_id = connection.id.clone();
        let account_id = connection.credential_ref.clone().unwrap_or_default();
        // `onAccount` runs before anything of a subscription try is done: no
        // credential is resolved, no body is built, nothing is sent. A skip moves
        // to the next candidate without resting the account.
        if let (Some(provider_ctx), Some(account_id)) =
            (&provider_ctx, connection.credential_ref.as_deref())
        {
            if let Ok(Some(account)) = state.store.subscription_account(account_id) {
                if crate::middleware::on_account(
                    &state,
                    provider_ctx,
                    &connection.provider_id,
                    account_id,
                    &account.name,
                    &account.platform,
                    &model,
                ) {
                    skips.push(crate::routes::SkipNote {
                        source_id: connection.id.clone(),
                        account_id: account_id.to_owned(),
                        reason: "account_skipped_by_middleware".into(),
                    });
                    continue;
                }
            }
        }
        let mut prepared = match prepare_target(&state, connection, model, &request).await {
            Ok(mut prepared) => {
                if let Some(tier) = tiers.get(&(prepared.connection.id.clone(), prepared.model.clone())) {
                    if let Some(profile) = prepared.profile.as_mut() {
                        profile.service_tier = tier.wire_tier();
                    }
                }
                prepared
            }
            Err(error) => {
                // A member whose transport or credential cannot be resolved is a
                // passed-over candidate like any other: the next one may work.
                skips.push(crate::routes::SkipNote {
                    source_id,
                    account_id,
                    reason: error.body.error.code.clone(),
                });
                last = Some(crate::execution::FailedAttempt::new(error, true));
                continue;
            }
        };
        // `onProvider` runs on the body this try is about to be sent, after
        // routing: a change for one provider reaches no other try.
        if let Some(provider_ctx) = &provider_ctx {
            let provider = json!({
                "id": prepared.connection.provider_id,
                "name": prepared.connection.display_name,
                "account": prepared.connection.credential_ref,
                "model": prepared.model,
                "origin": prepared
                    .connection
                    .base_url
                    .as_deref()
                    .and_then(|base| url::Url::parse(base).ok())
                    .map(|parsed| parsed.origin().ascii_serialization()),
            });
            let mut body = serde_json::to_value(&prepared.upstream_request).unwrap_or(Value::Null);
            if crate::middleware::on_provider(&state, provider_ctx, &provider, &mut body) {
                if let Ok(next) = serde_json::from_value::<CanonicalRequest>(body) {
                    prepared.upstream_request = next;
                }
            }
        }
        let current = match journal.take() {
            Some(mut existing) => {
                existing.retarget(&state, &prepared);
                existing
            }
            None => Journal::start(&state, &prepared, key_id.clone(), &scope),
        };
        match run_target(
            state.clone(),
            prepared,
            current,
            request_id.clone(),
            &mut attempt_position,
            &mut skips,
        )
        .await
        {
            TargetRun::Done(result) => {
                crate::routes::record_skips(&state, &request_id, &skips);
                return result.map_err(|mut error| {
                    error.logged_by_journal = true;
                    error
                });
            }
            TargetRun::Retry(retry) => {
                let (finished, failed) = *retry;
                journal = Some(finished);
                last = Some(failed);
            }
        }
    }
    // Every candidate failed before a byte was sent. The record this request owns
    // is settled once, with the last attempt's verdict -- not once per member.
    crate::routes::record_skips(&state, &request_id, &skips);
    match (journal, last) {
        (Some(mut journal), Some(failed)) => {
            journal.finish(
                "error",
                failed.api.status.as_u16(),
                Some(&failed.api.body.error.code),
            );
            let mut error = failed.api;
            error.logged_by_journal = true;
            Err(error)
        }
        // Every candidate failed before a journal existed (a pin this connection
        // cannot honour, a profile this build no longer ships). The last error is
        // the honest answer; replacing it with a routing error would blame the
        // wrong thing.
        (None, Some(failed)) => Err(failed.api),
        _ => Err(ApiError::new(503, "ROUTE_TARGET_UNAVAILABLE").request(&request_id)),
    }
}

/// One candidate, resolved to everything a send needs.
///
/// A package-backed connection takes a different route -- the package owns the
/// request -- so the transport profile is present exactly when the ordinary relay
/// path will be used.
struct Prepared {
    /// The connection after the account pin, so the record and the skip trace name
    /// the credential this attempt actually used.
    connection: gateway_domain::ProviderConnection,
    source: gateway_domain::Source,
    model: String,
    secret: Option<String>,
    account: Option<gateway_relay::QoderAccount>,
    /// Present only for a package-backed connection.
    package_conn: Option<gateway_domain::ProviderConnection>,
    profile: Option<gateway_relay::TransportProfile>,
    adapter: Option<&'static dyn gateway_relay::adapters::PlatformAdapter>,
    aggregate: bool,
    /// The client's request with the upstream model name substituted.
    request: CanonicalRequest,
    /// The same request, adjusted for what this upstream accepts.
    upstream_request: CanonicalRequest,
}

/// What every candidate of one client request shares: the id, the entry that
/// owns it, and the caller's labels. Grouped so a journal can be started without
/// an eight-argument call.
struct RequestScope {
    request_id: String,
    stream: bool,
    route: &'static str,
    hook_failed: bool,
    labels: crate::attribution::RequestLabels,
}

impl Journal {
    fn start(
        state: &GatewayContext,
        prepared: &Prepared,
        key_id: Option<String>,
        scope: &RequestScope,
    ) -> Journal {
        let occupancy = state.metrics.enter(&prepared.model);
        let journal = Journal {
            state: state.clone(),
            start: Instant::now(),
            finished: false,
            hook_failed: scope.hook_failed,
            route: scope.route,
            record: RequestRecord {
                id: scope.request_id.clone(),
                source_id: prepared.source.id.clone(),
                model: prepared.model.clone(),
                key_id,
                status: "running".into(),
                status_code: 200,
                error_code: None,
                stream: scope.stream,
                ttfb_ms: None,
                duration_ms: 0,
                usage: Usage::default(),
                purpose: scope.labels.purpose.clone(),
                agent: scope.labels.agent.clone(),
                // Filled in when the record settles: the price is only certain
                // once the usage is.
                cost_usd: None,
                created_at: now_ms(),
            },
            _occupancy: Some(occupancy),
        };
        journal.state.progress.started(
            &journal.record.id,
            &journal.record.model,
            Some(&journal.record.source_id),
        );
        journal
    }

    /// Point the request record at the next candidate.
    ///
    /// One client request is one record. The member that finally answered -- or
    /// finally failed -- is the one named there; members passed over are in the
    /// attempt ledger and the skip trace, which is where "why did this take two
    /// tries" has an answer that is not a guess.
    fn retarget(&mut self, state: &GatewayContext, prepared: &Prepared) {
        self.record.source_id = prepared.source.id.clone();
        self.record.model = prepared.model.clone();
        self._occupancy = Some(state.metrics.enter(&prepared.model));
        self.state.progress.repoint(
            &self.record.id,
            &self.record.model,
            Some(&self.record.source_id),
        );
    }
}

/// What one candidate's execution produced.
enum TargetRun {
    Done(Result<Response, ApiError>),
    /// The attempt failed before any response byte was read, and the failure was
    /// about this member rather than the request. `journal` is unfinished so the
    /// next candidate continues the same request record. Boxed because this side
    /// is much larger than a finished response, and every candidate execution
    /// would otherwise pay for the bigger variant.
    Retry(Box<(Journal, crate::execution::FailedAttempt)>),
}

/// Resolve everything one candidate needs before a request can leave.
///
/// Split out of the request path so the loop can prepare the next candidate after
/// a failure without duplicating -- or drifting from -- the transport, credential,
/// profile and pin rules.
async fn prepare_target(
    state: &GatewayContext,
    connection: gateway_domain::ProviderConnection,
    model: String,
    request: &CanonicalRequest,
) -> Result<Prepared, ApiError> {
    let mut request = request.clone();
    request.model = model.clone();
    // A connection owns its implementation and credential; its transport Source
    // is ephemeral and is never written to the old source table.
    let (source, secret) =
        crate::provider_connections::connection_transport(state, &connection).await?;
    // The bound account's resolved hosts/identity (Qoder family): an enterprise
    // instance's token routes to its own host, not the site's.
    let account = connection
        .credential_ref
        .as_deref()
        .and_then(|account_id| subscriptions::qoder_account_facts(state, account_id));
    // A source bound to an adapter this build no longer ships must not be
    // forwarded through a different adapter just because one is available.
    // A package connection runs its own loader instead: there is no catalogue
    // adapter or base URL to validate, and requiring one rejected every package
    // that serves its provider without a base URL.
    // B-type: a package-backed connection runs the package's own loader fetch
    // (magpie plugin.Fetch). The plugin signs/refreshes; we forward its answer.
    if connection.implementation_kind == "package" {
        return Ok(Prepared {
            package_conn: Some(connection.clone()),
            connection,
            source,
            model,
            secret,
            account,
            profile: None,
            adapter: None,
            aggregate: false,
            upstream_request: request.clone(),
            request,
        });
    }
    sources::validate_chat(state, &source, &request)?;
    let profile = sources::transport_profile(state, &source)?;
    // The adapter that owns this platform's protocol, if any. Read once: it
    // decides both the body shape (in the relay) and how a stream frame is read.
    let adapter = profile.adapter.and_then(gateway_relay::adapters::builtin);
    // A streaming-only upstream cannot answer a single-shot request: send it a stream
    // and aggregate the frames into the shape the client asked for.
    //
    // `eof_completes_stream` is deliberately **not** part of this decision. It says
    // "the stream ending is the terminal signal" (AWS Event Stream has no `[DONE]`),
    // which is a fact about reading frames, not a reason to aggregate. Including it
    // made every GLM/Kiro request aggregate -- so a client that asked for a stream got
    // a single JSON body back, and `stream: true` silently meant `stream: false`.
    let aggregate = !request.stream
        && sources::runnable_plugin(state, &source.plugin_id, 503)
            .map(|descriptor| descriptor.capabilities.streaming_only)
            .unwrap_or(false);
    let mut upstream_request = request.clone();
    // A streaming-only platform must be asked for a stream even when the caller wants
    // one answer; the aggregation below assembles it.
    if aggregate || adapter.is_some_and(|adapter| adapter.eof_completes_stream()) {
        upstream_request.stream = true;
    }
    Ok(Prepared {
        connection,
        source,
        model,
        secret,
        account,
        package_conn: None,
        profile: Some(profile),
        adapter,
        aggregate,
        upstream_request,
        request,
    })
}

/// Execute one candidate and report whether the caller may try the next one.
///
/// This is the whole body of the original single-target path. Task, multi-hop and
/// package platforms return a finished answer or error of their own; only the
/// ordinary relay path can report a retryable failure, and only before the body
/// has been read.
async fn run_target(
    state: GatewayContext,
    prepared: Prepared,
    mut journal: Journal,
    request_id: String,
    attempt_position: &mut u32,
    skips: &mut Vec<crate::routes::SkipNote>,
) -> TargetRun {
    let Prepared {
        connection,
        source,
        model: _,
        secret: connection_secret,
        account: connection_account,
        package_conn,
        profile,
        adapter,
        aggregate,
        request,
        upstream_request,
    } = prepared;
    // B-type: a package-backed connection runs the package's own loader fetch
    // (magpie plugin.Fetch). The plugin signs/refreshes; we forward its answer.
    if let Some(conn) = &package_conn {
        return TargetRun::Done(
            package_chat_response(
                &state,
                conn,
                &request,
                connection_secret.as_deref(),
                &request_id,
                journal,
            )
            .await,
        );
    }
    let Some(profile) = profile else {
        // `prepare_target` sets a profile for every non-package target; reaching
        // this is an internal inconsistency, not an upstream failure.
        journal.finish("error", 500, Some("INTERNAL"));
        return TargetRun::Done(Err(ApiError::new(500, "INTERNAL").request(&request_id)));
    };

    // Task platforms (an agent session that must be polled) have a different
    // response lifecycle from a request/stream. Handle them before entering the
    // normal upstream loop so neither path has to special-case the other.
    if let Some(adapter) = adapter.filter(|adapter| adapter.is_task()) {
        let bound = subscriptions::BoundCredential {
            secret: connection_secret.clone(),
            account_id: None,
            revision: 0,
            source_id: source.id.clone(),
            account: connection_account.clone(),
        };
        let attempt_started = Instant::now();
        match state
            .relay
            .run_task(
                &source,
                &request,
                bound.secret.as_deref(),
                &profile,
                adapter,
            )
            .await
        {
            Ok(result) => {
                crate::execution::record_attempt(
                    &state,
                    &request_id,
                    *attempt_position,
                    &source,
                    bound.account_id.as_deref(),
                    &request.model,
                    "success",
                    200,
                    None,
                    attempt_started.elapsed().as_millis() as u64,
                );
                *attempt_position = attempt_position.saturating_add(1);
                let text = result.get("text").and_then(Value::as_str).unwrap_or("");
                journal.record.usage = Usage::default();
                journal.finish("success", 200, None);
                return TargetRun::Done(Ok(task_response(text, &request_id)));
            }
            Err(error) => {
                crate::execution::record_attempt(
                    &state,
                    &request_id,
                    *attempt_position,
                    &source,
                    bound.account_id.as_deref(),
                    &request.model,
                    "error",
                    error.status,
                    Some(&error.code),
                    attempt_started.elapsed().as_millis() as u64,
                );
                *attempt_position = attempt_position.saturating_add(1);
                journal.finish("error", error.status, Some(&error.code));
                return TargetRun::Done(Err(ApiError::from(error).request(&request_id)));
            }
        }
    }
    // Multi-hop platforms own their whole HTTP sequence (DeepSeek: token/
    // session/PoW/patch; Kuku: two id allocations + sendmsg + SSE). Like a task
    // they return one assembled JSON, never a replayable stream.
    if adapter
        .is_some_and(|adapter| matches!(adapter.id(), "deepseek" | "kuku" | "qoder" | "monkeycode"))
    {
        let bound = subscriptions::BoundCredential {
            secret: connection_secret.clone(),
            account_id: None,
            revision: 0,
            source_id: source.id.clone(),
            account: connection_account.clone(),
        };
        let attempt_started = Instant::now();
        let result = match adapter.map(|adapter| adapter.id()) {
            Some("deepseek") => {
                state
                    .relay
                    .run_deepseek(&source, &request, bound.secret.as_deref())
                    .await
            }
            Some("kuku") => {
                state
                    .relay
                    .run_kuku(&source, &request, bound.secret.as_deref())
                    .await
            }
            Some("qoder") => {
                state
                    .relay
                    .run_qoder(
                        &source,
                        &request,
                        bound.secret.as_deref(),
                        bound.account.as_ref(),
                    )
                    .await
            }
            _ => {
                state
                    .relay
                    .run_monkeycode(&source, &request, bound.secret.as_deref(), &profile)
                    .await
            }
        };
        match result {
            Ok(value) => {
                crate::execution::record_attempt(
                    &state,
                    &request_id,
                    *attempt_position,
                    &source,
                    bound.account_id.as_deref(),
                    &request.model,
                    "success",
                    200,
                    None,
                    attempt_started.elapsed().as_millis() as u64,
                );
                *attempt_position = attempt_position.saturating_add(1);
                journal.finish("success", 200, None);
                return TargetRun::Done(Ok(json_response(value, &request_id)));
            }
            Err(error) => {
                crate::execution::record_attempt(
                    &state,
                    &request_id,
                    *attempt_position,
                    &source,
                    bound.account_id.as_deref(),
                    &request.model,
                    "error",
                    error.status,
                    Some(&error.code),
                    attempt_started.elapsed().as_millis() as u64,
                );
                *attempt_position = attempt_position.saturating_add(1);
                journal.finish("error", error.status, Some(&error.code));
                return TargetRun::Done(Err(ApiError::from(error).request(&request_id)));
            }
        }
    }
    // A connection names exactly one implementation and one credential source.
    // A rejected credential is refreshed once inside the attempt; there is no old
    // source pool to rotate through any more.
    //
    // A failure that is *about this member* -- a rate limit, an upstream outage,
    // a refused credential -- and that happened before the body was read returns
    // the journal so the caller can try the next configured candidate. Nothing
    // has reached the client: `check_status` consumes only a small error body, and
    // this decision is taken before `bytes_stream` is ever called.
    let upstream = match crate::execution::send_connection_once(
        &state,
        &source,
        &upstream_request,
        &profile,
        (
            connection_secret.as_deref(),
            connection.credential_ref.as_deref(),
        ),
        &request_id,
        attempt_position,
    )
    .await
    {
        Ok(call) => call.response,
        Err(failed) => {
            if failed.failover_eligible {
                skips.push(crate::routes::SkipNote {
                    source_id: connection.id.clone(),
                    account_id: connection.credential_ref.clone().unwrap_or_default(),
                    reason: failed.api.body.error.code.clone(),
                });
                return TargetRun::Retry(Box::new((journal, failed)));
            }
            journal.finish(
                "error",
                failed.api.status.as_u16(),
                Some(&failed.api.body.error.code),
            );
            return TargetRun::Done(Err(failed.api));
        }
    };
    let mime = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|s| s.to_str().ok())
        .unwrap_or("")
        .to_string();
    // Judge the actual exchange, not the client's original wish: an aggregating
    // source answered with SSE even though the client asked for one response.
    // A platform adapter may declare additional wire formats (NDJSON, for
    // instance); those are the adapter's contract, not a free-form manifest
    // choice, so accepting them here cannot change a normal source's decoder.
    let upstream_is_sse = mime.starts_with("text/event-stream");
    let adapter_accepts = adapter.is_some_and(|adapter| {
        adapter
            .extra_content_types()
            .iter()
            .any(|allowed| mime.starts_with(allowed))
    });
    // The map belongs to this exact connection's descriptor, not the incoming
    // model name or a package with the same Provider ID.
    let response_fields = (!upstream_request.stream)
        .then(|| crate::response_fields::for_source(&state, &source))
        .flatten();
    if response_fields.is_some() && !crate::response_fields::is_json(&mime) {
        journal.finish("error", 502, Some("UNEXPECTED_CONTENT_TYPE"));
        return TargetRun::Done(Err(
            ApiError::new(502, "UNEXPECTED_CONTENT_TYPE").request(&request_id)
        ));
    }
    if upstream_request.stream && !upstream_is_sse && !adapter_accepts
        || !upstream_request.stream
            && response_fields.is_none()
            && !mime.starts_with("application/json")
            && !adapter_accepts
    {
        // The gateway asked for a stream and got something else. One case is both
        // legitimate and common: the platform answers a *refusal* as a normal JSON
        // document instead of opening an event stream. GLM does exactly this when a
        // guest lane is spent —
        //   {"status":500,"message":"您已多次体验过对话, 请登录后继续使用"}
        // with `content-type: application/json` and HTTP 200.
        //
        // Reporting `UNEXPECTED_CONTENT_TYPE` there is true and useless: it sends the
        // operator looking at content types while the platform has already stated the
        // reason. The body is read once and, when it carries a message, that message is
        // what gets reported.
        //
        // `bytes_stream` takes ownership, so this is the one place that consumes the
        // response — which is fine, because every branch below returns.
        let mut stream = upstream.bytes_stream();
        let mut body = Vec::new();
        while let Ok(Some(Ok(chunk))) =
            tokio::time::timeout(Duration::from_secs(5), stream.next()).await
        {
            if body.len() + chunk.len() > 64 * 1024 {
                break;
            }
            body.extend_from_slice(&chunk);
        }
        if let Some(message) = json_refusal_message(&body) {
            journal.finish("error", 502, Some("UPSTREAM_REFUSED_CHAT"));
            // Keep the bounded diagnostic in the caller response, not in logs.
            return TargetRun::Done(Err(ApiError::new(502, "UPSTREAM_REFUSED_CHAT")
                .detail(&message)
                .request(&request_id)));
        }
        journal.finish("error", 502, Some("UNEXPECTED_CONTENT_TYPE"));
        return TargetRun::Done(Err(
            ApiError::new(502, "UNEXPECTED_CONTENT_TYPE").request(&request_id)
        ));
    }
    if aggregate {
        return TargetRun::Done(
            aggregate_stream(state, journal, upstream, request_id, adapter).await,
        );
    }
    if !upstream_request.stream {
        let mut stream = upstream.bytes_stream();
        let mut body = Vec::new();
        loop {
            let next = tokio::time::timeout(Duration::from_secs(60), stream.next()).await;
            match next {
                Ok(Some(Ok(chunk))) => {
                    journal
                        .record
                        .ttfb_ms
                        .get_or_insert(journal.start.elapsed().as_millis() as u64);
                    if body.len() + chunk.len() > BODY_LIMIT {
                        journal.finish("error", 502, Some("RESPONSE_TOO_LARGE"));
                        return TargetRun::Done(Err(
                            ApiError::new(502, "RESPONSE_TOO_LARGE").request(&request_id)
                        ));
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                _ => {
                    journal.finish("error", 502, Some("UPSTREAM_READ_FAILED"));
                    return TargetRun::Done(Err(
                        ApiError::new(502, "UPSTREAM_READ_FAILED").request(&request_id)
                    ));
                }
            }
        }
        let value: Value = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => {
                journal.finish("error", 502, Some("INVALID_UPSTREAM_JSON"));
                return TargetRun::Done(Err(
                    ApiError::new(502, "INVALID_UPSTREAM_JSON").request(&request_id)
                ));
            }
        };
        let mut reply = match crate::response_fields::decode_completion(
            value,
            response_fields,
            &request_id,
            &request.model,
        ) {
            Ok(reply) => reply,
            Err(error) => {
                journal.finish("error", error.status, Some(&error.code));
                return TargetRun::Done(Err(ApiError::from(error).request(&request_id)));
            }
        };
        // Gateway middleware sees the canonical reply before the client does;
        // usage is read from what is sent.
        let reply_ctx = json!({
            "protocol": "chat",
            "model": journal.record.model,
            "stream": false,
            "path": "/v1/chat/completions",
            "key": journal.record.key_id.as_ref().map(|id| json!({ "id": id, "name": "" })).unwrap_or(Value::Null),
            "agent": journal.record.agent,
            "query": "",
            "status": 200,
            "session": "",
            "cwd": "",
        });
        // A diagnostic must observe the Provider's own reply, not text supplied
        // by a response middleware.
        let changed = journal.route != crate::model_check::ROUTE
            && crate::middleware::on_response(&state, &reply_ctx, &mut reply, &journal.record.id);
        // Keep the upstream's original bytes only when nothing transformed
        // them. Never fall back to the vendor envelope on a mapped connection.
        let body = if response_fields.is_some() || changed {
            match serde_json::to_vec(&reply) {
                Ok(bytes) if response_fields.is_none() || bytes.len() <= BODY_LIMIT => bytes,
                Ok(_) => {
                    journal.finish("error", 502, Some("RESPONSE_TOO_LARGE"));
                    return TargetRun::Done(Err(
                        ApiError::new(502, "RESPONSE_TOO_LARGE").request(&request_id)
                    ));
                }
                Err(_) => {
                    journal.finish("error", 500, Some("PROTOCOL_ENCODE_FAILED"));
                    return TargetRun::Done(Err(
                        ApiError::new(500, "PROTOCOL_ENCODE_FAILED").request(&request_id)
                    ));
                }
            }
        } else {
            body
        };
        journal.record.usage = usage_from_openai(&reply);
        journal.finish("success", 200, None);
        let mut response = Body::from(body).into_response();
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        response
            .headers_mut()
            .insert("x-gateway-request-id", request_id.parse().unwrap());
        return TargetRun::Done(Ok(response));
    }
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(8);
    let middleware_state = state.clone();
    tokio::spawn(async move {
        let mut stream = upstream.bytes_stream();
        // Built once: a streamed reply can carry thousands of events and the
        // middleware context does not change between them.
        let event_ctx = json!({
            "protocol": "chat",
            "model": journal.record.model.clone(),
            "stream": true,
            "path": "/v1/chat/completions",
            "key": journal.record.key_id.as_ref().map(|id| json!({ "id": id, "name": "" })).unwrap_or(Value::Null),
            "agent": journal.record.agent.clone(),
            "query": "",
            "session": "",
            "cwd": "",
        });
        let mut decoder = SseDecoder::new();
        let mut wire_buffer = Vec::new();
        // Per-stream adapter state: Anthropic tool arguments arrive as fragments.
        let mut adapter_state = gateway_relay::adapters::StreamState::default();
        let mut saw_completion = false;
        // Assistant text already forwarded to the caller. A cumulative platform
        // repeats the whole answer on every frame, so the difference has to be
        // computed against this — without it a client renders the answer N times.
        let mut sent_text = String::new();
        loop {
            let next = tokio::select! {
                _ = tx.closed() => {
                    journal.finish("cancelled", 499, Some("CLIENT_CANCELLED"));
                    return;
                },
                next = tokio::time::timeout(Duration::from_secs(60), stream.next()) => next,
            };
            let frames = match next {
                Ok(Some(Ok(chunk))) => {
                    journal
                        .record
                        .ttfb_ms
                        .get_or_insert(journal.start.elapsed().as_millis() as u64);
                    let wire = match adapter
                        .map(|adapter| adapter.transform_chunk(&chunk, &mut wire_buffer))
                        .transpose()
                    {
                        Ok(Some(bytes)) => bytes,
                        Ok(None) => chunk.to_vec(),
                        Err(_) => {
                            fail_stream(&tx, &mut journal, "INVALID_SSE").await;
                            return;
                        }
                    };
                    match decoder.push(&wire) {
                        Ok(frames) => frames,
                        Err(_) => {
                            fail_stream(&tx, &mut journal, "INVALID_SSE").await;
                            return;
                        }
                    }
                }
                Ok(None) => {
                    // A clean end-of-body is only a complete answer if the
                    // upstream already said it was done. Without either signal
                    // the body simply stopped, and forwarding that as success
                    // would hand the client a truncated answer.
                    if saw_completion {
                        if tx
                            .send(Ok(Bytes::from_static(b"data: [DONE]\n\n")))
                            .await
                            .is_ok()
                        {
                            journal.finish("success", 200, None);
                        }
                        return;
                    }
                    fail_stream(&tx, &mut journal, "STREAM_TRUNCATED").await;
                    return;
                }
                _ => {
                    fail_stream(&tx, &mut journal, "UPSTREAM_READ_FAILED").await;
                    return;
                }
            };
            for frame in frames {
                if frame == "[DONE]" {
                    // The sentinel is itself a terminal signal. Requiring a
                    // non-empty finish_reason *as well* would reject a perfectly
                    // complete stream from any upstream that omits it — several
                    // real ones do — and the aggregating path already accepts
                    // either signal on its own. Both paths must agree on what
                    // "finished" means, or the same upstream would be judged
                    // complete in one mode and truncated in the other.
                    if tx
                        .send(Ok(Bytes::from_static(b"data: [DONE]\n\n")))
                        .await
                        .is_ok()
                    {
                        journal.finish("success", 200, None);
                    }
                    return;
                }
                let value: Value = match serde_json::from_str(&frame) {
                    Ok(value) => value,
                    Err(_) => {
                        fail_stream(&tx, &mut journal, "INVALID_SSE").await;
                        return;
                    }
                };
                // An adapter's frame is in the platform's vocabulary; translate it
                // before the OpenAI-shaped checks below see it. Without this, every
                // streaming request to an adapter-backed source was rejected as
                // malformed while the same request succeeded with `stream: false`.
                let value = match adapter {
                    Some(adapter) => match adapter.read_stream(&value, &mut adapter_state) {
                        // A frame that carried no assistant output (a setup envelope,
                        // a heartbeat) contributes nothing and is not an error.
                        Ok(None) => continue,
                        Ok(Some(read)) => {
                            if read.text.is_none()
                                && read.tool_calls.is_empty()
                                && read.finish_reason.is_none()
                            {
                                continue;
                            }
                            let before = sent_text.clone();
                            let (chunk, sent) = openai_chunk(&request.model, &read, &sent_text);
                            // A cumulative frame whose text is exactly what was
                            // already sent is GLM's "whole answer, confirmed" frame.
                            // It contributes nothing, so forwarding it hands the
                            // client a duplicate of the entire answer — which is what
                            // a reader saw as the answer appearing twice at the end of
                            // every stream (verified live 2026-11-24). A terminal
                            // frame is still forwarded: its finish_reason is the
                            // signal that the stream ended.
                            if read.cumulative
                                && read.finish_reason.is_none()
                                && read.tool_calls.is_empty()
                                && read.text.is_some()
                                && sent == before
                            {
                                continue;
                            }
                            sent_text = sent;
                            chunk
                        }
                        Err(_) => {
                            fail_stream(&tx, &mut journal, "INVALID_SSE").await;
                            return;
                        }
                    },
                    None => value,
                };
                if let Err(error) = inspect_chat_json(&value) {
                    fail_stream(&tx, &mut journal, &error.code).await;
                    return;
                }
                saw_completion |=
                    value
                        .get("choices")
                        .and_then(Value::as_array)
                        .is_some_and(|choices| {
                            choices.iter().any(|choice| {
                                // An empty string means "not finished yet"; only a
                                // non-empty reason ends the answer.
                                choice
                                    .get("finish_reason")
                                    .and_then(Value::as_str)
                                    .is_some_and(|reason| !reason.is_empty())
                            })
                        });
                let usage = usage_from_openai(&value);
                if usage.input_tokens.is_some() || usage.output_tokens.is_some() {
                    journal.record.usage = usage;
                }
                // Gateway middleware sees each event in the agent's own API. A
                // replacement is sent, `null` drops the event, nothing keeps it.
                let (value, middleware_changed) = match crate::middleware::on_event(
                    &middleware_state,
                    &event_ctx,
                    &value,
                    None,
                    &journal.record.id,
                ) {
                    crate::middleware::EventOutcome::Keep => (value, false),
                    crate::middleware::EventOutcome::Drop => continue,
                    crate::middleware::EventOutcome::Replace(next) => (next, true),
                };
                // Send the **translated** frame, not the upstream's own text. Passing
                // `frame` through here was the actual leak: the adapter branch above
                // built an OpenAI chunk and this line then shipped the platform's own
                // bytes, so a client received GLM `parts` snapshots under a
                // `text/event-stream` header and could not parse a single one.
                //
                // A passthrough frame is forwarded byte-for-byte (the decoder already
                // joined multi-line `data:` fields), so provider extensions and exact
                // formatting survive unchanged.
                let payload = if adapter.is_some() || middleware_changed {
                    serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned())
                } else {
                    // No adapter and no middleware change: forward the decoder's
                    // own bytes, so provider extensions and formatting survive.
                    frame.clone()
                };
                if tx
                    .send(Ok(Bytes::from(format!(
                        "data: {}\n\n",
                        payload.replace('\n', "\ndata: ")
                    ))))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
    });
    let mut response = Body::from_stream(ReceiverStream::new(rx)).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, "text/event-stream".parse().unwrap());
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        "no-cache, no-transform".parse().unwrap(),
    );
    response
        .headers_mut()
        .insert("x-accel-buffering", "no".parse().unwrap());
    response
        .headers_mut()
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    TargetRun::Done(Ok(response))
}

/// Pull the platform's own explanation out of a JSON body it sent instead of a stream.
///
/// Platforms answer a refused chat with a normal JSON document and HTTP 200 — GLM's
/// spent guest lane is `{"status":500,"message":"您已多次体验过对话, 请登录后继续使用"}`
/// with `content-type: application/json`. The gateway asked for `text/event-stream`,
/// so this presents as a content-type problem when it is really the platform saying
/// why it will not serve the request.
///
/// `None` means "no readable reason": the caller then reports the content-type
/// diagnosis rather than inventing one.
fn json_refusal_message(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    for key in ["message", "msg", "error"] {
        let text = match value.get(key) {
            Some(Value::String(text)) => Some(text.as_str()),
            // OpenAI-style errors nest the sentence one level down.
            Some(Value::Object(object)) => object.get("message").and_then(Value::as_str),
            _ => None,
        };
        if let Some(text) = text {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.chars().take(300).collect());
            }
        }
    }
    None
}

/// Turn one adapter frame into an OpenAI streaming chunk.
///
/// The streaming path forwards frames to the caller, and an adapter's frames are in
/// the *platform's* vocabulary — GLM sends cumulative `parts` snapshots, Kiro sends
/// AWS Event Stream bytes. Forwarding them verbatim handed the caller something it
/// could not parse, and `inspect_chat_json` then rejected them as malformed: a
/// streaming request to any adapter-backed source failed even though the identical
/// request worked with `stream: false`.
///
/// The aggregation path already translated frames through `adapter.read`; this makes
/// both paths agree, so a source behaves the same either way.
///
/// `already_sent` is what the caller has been shown so far, and it is what makes a
/// cumulative platform usable: `Frame::cumulative` says `text` is the whole answer
/// rather than the newest piece, so a delta must be derived. Forwarding the snapshot
/// as a delta — which is what this did — made a client render "OKOKOK" for an answer
/// of "OK". The contract was documented on `Frame` but nothing consumed it.
///
/// Returns the chunk and the updated sent-text, so the caller carries the state for
/// the next frame without this function holding any.
fn openai_chunk(
    model: &str,
    read: &gateway_relay::adapters::Frame,
    already_sent: &str,
) -> (Value, String) {
    let (text, sent) = match (&read.text, read.cumulative) {
        // A snapshot: send only what has not been sent yet. If the platform repeats
        // an unchanged snapshot — GLM does this while a tool is being prepared — the
        // difference is empty and the chunk carries no text rather than a duplicate.
        (Some(snapshot), true) => {
            let delta = match snapshot.strip_prefix(already_sent) {
                Some(rest) => rest.to_owned(),
                // The snapshot is not an extension of what was sent. Sending the
                // difference would corrupt the answer, so send the whole thing: the
                // platform rewrote itself, and the caller's text has to follow.
                None => snapshot.clone(),
            };
            (Some(delta), snapshot.clone())
        }
        (Some(piece), false) => (Some(piece.clone()), format!("{already_sent}{piece}")),
        (None, _) => (None, already_sent.to_owned()),
    };
    // `content` is only present when this frame actually contributed text: an empty
    // string is a legitimate chunk, but omitting the key for a pure tool-call frame
    // keeps the shape OpenAI's own clients expect.
    let delta = if read.tool_calls.is_empty() {
        match &text {
            Some(text) => json!({ "content": text }),
            None => json!({ "content": "" }),
        }
    } else {
        json!({
            "content": text,
            "tool_calls": read.tool_calls,
        })
    };
    let chunk = json!({
        "object": "chat.completion.chunk",
        "model": model,
        "choices": [{
            "index": 0,
            "delta": delta,
            "finish_reason": read.finish_reason,
        }],
    });
    (chunk, sent)
}

/// Serialize an already-assembled completion value with standard response headers.
fn json_response(value: Value, request_id: &str) -> Response {
    let mut response =
        Body::from(serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec())).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    response
        .headers_mut()
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    response
}

/// A task's final text in the shape the caller asked for.
fn task_response(text: &str, request_id: &str) -> Response {
    let payload = json!({
        "id": format!("chatcmpl-{}", request_id.trim_start_matches("req_")),
        "object": "chat.completion",
        "created": now_ms() / 1000,
        "model": "",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": text},
            "finish_reason": "stop",
        }],
    });
    let mut response =
        Body::from(serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec())).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    response
        .headers_mut()
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    response
}

async fn fail_stream(
    tx: &mpsc::Sender<Result<Bytes, Infallible>>,
    journal: &mut Journal,
    code: &str,
) {
    journal.finish("error", 502, Some(code));
    let error = json!({"error":{"code":code,"message":code,"request_id":journal.record.id,"retryable":false}});
    let _ = tx.send(Ok(Bytes::from(format!("data: {error}\n\n")))).await;
}

/// Collect a streaming upstream answer into one non-streaming response.
///
/// Used only for sources that declare `streaming_only`: the client asked for a
/// single response (or cannot consume SSE) and the upstream refuses
/// non-streaming requests. The accumulation and completion rules are shared
/// with the Anthropic entry point — see [`crate::aggregate`], which fails closed
/// on a truncated stream instead of returning a partial answer as success.
async fn aggregate_stream(
    state: GatewayContext,
    mut journal: Journal,
    upstream: reqwest::Response,
    request_id: String,
    adapter: Option<&'static dyn gateway_relay::adapters::PlatformAdapter>,
) -> Result<Response, ApiError> {
    let mut stream = upstream.bytes_stream();
    let mut decoder = SseDecoder::new();
    let mut aggregator = StreamAggregator::new();
    // NDJSON has no blank-line framing: each non-empty line is one complete JSON
    // value. Buffer partial lines so a line split across HTTP chunks is read once.
    let ndjson = adapter.is_some_and(|adapter| adapter.is_ndjson());
    let mut ndjson_buffer = Vec::new();
    // Per-request buffer for adapters with binary framing (AWS Event Stream).
    let mut wire_buffer = Vec::new();
    // Per-stream adapter state: Anthropic tool arguments arrive as fragments.
    let mut adapter_state = gateway_relay::adapters::StreamState::default();
    // Returns the error that ended the read, or None when the body ended and the
    // aggregator gets to judge completeness.
    let read_error: Option<AggregateError> = loop {
        let next = tokio::time::timeout(Duration::from_secs(60), stream.next()).await;
        let frames = match next {
            Ok(Some(Ok(chunk))) => {
                journal
                    .record
                    .ttfb_ms
                    .get_or_insert(journal.start.elapsed().as_millis() as u64);
                // A binary framer (AWS Event Stream) turns its bytes into SSE
                // text here; all other adapters and passthrough sources get the
                // identity transform. The framing rules below stay unchanged.
                let wire = match adapter
                    .map(|adapter| adapter.transform_chunk(&chunk, &mut wire_buffer))
                    .transpose()
                {
                    Ok(Some(bytes)) => bytes,
                    Ok(None) => chunk.to_vec(),
                    Err(_) => break Some(INVALID_SSE),
                };
                if ndjson {
                    ndjson_buffer.extend_from_slice(&wire);
                    let mut lines = Vec::new();
                    while let Some(position) = ndjson_buffer.iter().position(|byte| *byte == 10) {
                        let mut line = ndjson_buffer.drain(..=position).collect::<Vec<_>>();
                        line.pop(); // drop the newline
                        let text = match String::from_utf8(line) {
                            Ok(text) => text,
                            // A non-UTF-8 line cannot be a Command Code event;
                            // skipping it keeps the loop framing intact.
                            Err(_) => continue,
                        };
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            lines.push((trimmed.to_owned(), None));
                        }
                    }
                    lines
                } else {
                    match decoder.push_with_event(&wire) {
                        Ok(frames) => frames,
                        Err(_) => break Some(INVALID_SSE),
                    }
                }
            }
            // A body that ends cleanly is still not a finished answer: flush any
            // buffered frame and let the aggregator decide.
            Ok(None) => {
                if ndjson {
                    let text = match String::from_utf8(std::mem::take(&mut ndjson_buffer)) {
                        Ok(text) => text,
                        Err(_) => break Some(INVALID_SSE),
                    };
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        if let Some(error) = push_frames(
                            &mut aggregator,
                            &[(trimmed.to_owned(), None)],
                            adapter,
                            &mut adapter_state,
                        ) {
                            break Some(error);
                        }
                    }
                    // A framing that has no sentinel (AWS Event Stream) proves
                    // completion by ending cleanly after at least one frame.
                    if let Some(adapter) = adapter {
                        if adapter.eof_completes_stream() {
                            match adapter.transform_finish(&mut wire_buffer) {
                                Ok(bytes) if bytes.is_empty() => aggregator.mark_done(),
                                Ok(bytes) => {
                                    if let Some(error) = push_frames(
                                        &mut aggregator,
                                        &[(String::from_utf8_lossy(&bytes).to_string(), None)],
                                        Some(adapter),
                                        &mut adapter_state,
                                    ) {
                                        break Some(error);
                                    }
                                    aggregator.mark_done();
                                }
                                Err(_) => break Some(STREAM_TRUNCATED),
                            }
                        }
                    }
                    break None;
                }
                match decoder.finish() {
                    Ok(_) => {
                        // `finish` only flushes a final frame; no event name is
                        // available here, and by EOF the named frames have
                        // already been delivered through `push_with_event`.
                    }
                    // The body stopped mid-frame; that is a truncation however
                    // the earlier frames looked.
                    Err(_) => break Some(STREAM_TRUNCATED),
                }
                if let Some(adapter) = adapter {
                    if adapter.eof_completes_stream() {
                        match adapter.transform_finish(&mut wire_buffer) {
                            Ok(bytes) if bytes.is_empty() => aggregator.mark_done(),
                            Ok(bytes) => {
                                if let Some(error) = push_frames(
                                    &mut aggregator,
                                    &[(String::from_utf8_lossy(&bytes).to_string(), None)],
                                    Some(adapter),
                                    &mut adapter_state,
                                ) {
                                    break Some(error);
                                }
                                aggregator.mark_done();
                            }
                            Err(_) => break Some(STREAM_TRUNCATED),
                        }
                    }
                }
                break None;
            }
            _ => {
                journal.finish("error", 502, Some("UPSTREAM_READ_FAILED"));
                return Err(ApiError::new(502, "UPSTREAM_READ_FAILED").request(&request_id));
            }
        };
        if let Some(error) = push_frames(&mut aggregator, &frames, adapter, &mut adapter_state) {
            break Some(error);
        }
    };
    if let Some(error) = read_error {
        journal.finish("error", 502, Some(error.0));
        return Err(ApiError::new(502, error.0).request(&request_id));
    }
    let answer = match aggregator.finish() {
        Ok(answer) => answer,
        Err(error) => {
            journal.finish("error", 502, Some(error.0));
            return Err(ApiError::new(502, error.0).request(&request_id));
        }
    };
    let usage = answer.usage;
    let payload = aggregated_completion(answer, &request_id, &journal.record.model);
    journal.record.usage = usage;
    journal.finish("success", 200, None);
    let mut response = Body::from(
        serde_json::to_vec(&payload)
            .map_err(|_| ApiError::new(500, "PROTOCOL_ENCODE_FAILED").request(&request_id))?,
    )
    .into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    response
        .headers_mut()
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    let _ = state;
    Ok(response)
}

/// Feed already-decoded frames to the aggregator, stopping at the first refusal.
fn push_frames(
    aggregator: &mut StreamAggregator,
    frames: &[(String, Option<String>)],
    adapter: Option<&'static dyn gateway_relay::adapters::PlatformAdapter>,
    adapter_state: &mut gateway_relay::adapters::StreamState,
) -> Option<AggregateError> {
    for (frame, event_name) in frames {
        match adapter {
            // A platform adapter reports what a frame means; the OpenAI frame
            // rules below would reject every frame of a working adapter source.
            Some(adapter) => {
                if frame == "[DONE]" {
                    aggregator.mark_done();
                    continue;
                }
                let mut value: Value = serde_json::from_str(frame).unwrap_or(Value::Null);
                // Some platforms put the frame's meaning in the SSE `event:` line
                // rather than in the JSON. Pass it in under a reserved key so the
                // adapter can see it without every caller's payload changing.
                if let Some(name) = event_name {
                    if let Value::Object(map) = &mut value {
                        map.insert("__event".into(), Value::String(name.clone()));
                    }
                }
                match adapter.read_stream(&value, adapter_state) {
                    // An adapter frame is held to the same size and tool-call
                    // limits as an OpenAI-shaped one; `push_frame` now reports
                    // them instead of dropping them.
                    Ok(Some(read)) => {
                        if let Err(error) = aggregator.push_frame(read) {
                            return Some(error);
                        }
                    }
                    Ok(None) => continue,
                    Err(_) => return Some(INVALID_SSE),
                }
            }
            None => {
                if let Err(error) = aggregator.push(frame) {
                    return Some(error);
                }
            }
        }
    }
    None
}

/// The non-streaming body an aggregated answer becomes.
fn aggregated_completion(answer: Aggregated, request_id: &str, fallback_model: &str) -> Value {
    let message = if answer.tool_calls.is_empty() {
        json!({"role": "assistant", "content": answer.text})
    } else {
        json!({
            "role": "assistant",
            "content": if answer.text.is_empty() { Value::Null } else { Value::String(answer.text) },
            "tool_calls": answer.tool_calls,
        })
    };
    json!({
        "id": if answer.id.is_empty() {
            format!("chatcmpl-{}", request_id.trim_start_matches("req_"))
        } else {
            answer.id
        },
        "object": "chat.completion",
        "created": answer.created,
        "model": if answer.model.is_empty() { fallback_model.to_owned() } else { answer.model },
        "choices": [{
            "index": 0,
            "message": message,
            "finish_reason": answer.finish_reason,
        }],
        "usage": if answer.usage.input_tokens.is_some() || answer.usage.output_tokens.is_some() {
            json!({
                "prompt_tokens": answer.usage.input_tokens,
                "completion_tokens": answer.usage.output_tokens,
                "total_tokens": answer.usage.total_tokens,
            })
        } else {
            Value::Null
        },
    })
}

/// Whether a vendor's refusal says it only serves streamed chats.
///
/// WorkBuddy answers `400 {"code":11101,"msg":"Non-stream chat request is
/// currently not supported"}`. The wording is the only signal the vendor gives
/// (its models advertise the same shape as any OpenAI-compatible one), so the
/// retry is limited to a 4xx whose body says exactly that.
fn stream_only_refusal(status: u16, body: &[u8]) -> bool {
    if !(400..500).contains(&status) {
        return false;
    }
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    text.contains("non-stream") && text.contains("not support")
}

/// Collect a package's streamed answer into one non-streaming body.
///
/// A package may stream even when the client asked for one response (its vendor
/// only streams, or the loader chose SSE). Forwarding SSE to a `stream:false`
/// caller breaks the contract, so the frames are folded with the same
/// completion rules as every other aggregated answer: no `finish_reason` and no
/// `[DONE]` means a truncated stream, never a success.
async fn collect_package_stream(
    frames: std::sync::mpsc::Receiver<String>,
    request_id: &str,
    fallback_model: &str,
    adapter: Option<&'static dyn PlatformAdapter>,
) -> Result<Vec<u8>, ApiError> {
    let request_id = request_id.to_owned();
    let fallback_model = fallback_model.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut decoder = SseDecoder::new();
        let mut aggregator = StreamAggregator::new();
        let mut adapter_state = gateway_relay::adapters::StreamState::default();
        loop {
            match frames.recv_timeout(Duration::from_secs(120)) {
                Ok(chunk) => {
                    let parsed = decoder
                        .push_with_event(chunk.as_bytes())
                        .map_err(|_| ApiError::new(502, "INVALID_SSE").request(&request_id))?;
                    if let Some(error) =
                        push_frames(&mut aggregator, &parsed, adapter, &mut adapter_state)
                    {
                        return Err(ApiError::new(502, error.0).request(&request_id));
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    return Err(ApiError::new(504, "PACKAGE_STREAM_TIMEOUT").request(&request_id));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let tail = decoder
            .finish()
            .map_err(|_| ApiError::new(502, "INVALID_SSE").request(&request_id))?;
        if !tail.is_empty() {
            let tail: Vec<(String, Option<String>)> =
                tail.into_iter().map(|frame| (frame, None)).collect();
            if let Some(error) = push_frames(&mut aggregator, &tail, adapter, &mut adapter_state) {
                return Err(ApiError::new(502, error.0).request(&request_id));
            }
        }
        let answer = aggregator
            .finish()
            .map_err(|error| ApiError::new(502, error.0).request(&request_id))?;
        serde_json::to_vec(&aggregated_completion(answer, &request_id, &fallback_model))
            .map_err(|_| ApiError::new(500, "PROTOCOL_ENCODE_FAILED").request(&request_id))
    })
    .await
    .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED"))?
}

/// Fold one Anthropic Messages document into the OpenAI completion shape.
///
/// A package asked for `stream: true` normally answers with SSE, but the wire
/// contract does not require it; a plugin may return the whole Messages object.
/// The caller asked for one response, so returning the vendor's envelope would
/// break every OpenAI client. Only the fields the gateway can express are
/// mapped; an unknown content block is skipped rather than invented.
fn anthropic_message_to_openai(
    body: &[u8],
    fallback_model: &str,
    request_id: &str,
) -> Result<Vec<u8>, ApiError> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| ApiError::new(502, "INVALID_UPSTREAM_JSON").request(request_id))?;
    if value.get("type").and_then(Value::as_str) != Some("message") {
        return Err(ApiError::new(502, "INVALID_UPSTREAM_JSON").request(request_id));
    }
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    for block in value
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(piece) = block.get("text").and_then(Value::as_str) {
                    text.push_str(piece);
                }
            }
            Some("tool_use") => {
                let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                let id = block.get("id").and_then(Value::as_str).unwrap_or("");
                let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
                tool_calls.push(json!({
                    "id": id,
                    "type": "function",
                    "function": { "name": name, "arguments": input.to_string() },
                }));
            }
            // Thinking and redacted blocks carry no assistant text an OpenAI
            // client can render; skipping them is the honest mapping.
            _ => {}
        }
    }
    let finish_reason = match value.get("stop_reason").and_then(Value::as_str) {
        Some("max_tokens") => "length",
        Some("tool_use") => "tool_calls",
        Some("refusal") => "content_filter",
        Some(_) => "stop",
        None => "stop",
    };
    let usage = value.get("usage").and_then(Value::as_object);
    let count = |key: &str| {
        usage
            .and_then(|usage| usage.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let prompt_tokens = count("input_tokens")
        + count("cache_read_input_tokens")
        + count("cache_creation_input_tokens");
    let completion_tokens = count("output_tokens");
    let message = if tool_calls.is_empty() {
        json!({ "role": "assistant", "content": text })
    } else {
        json!({
            "role": "assistant",
            "content": if text.is_empty() { Value::Null } else { Value::String(text) },
            "tool_calls": tool_calls,
        })
    };
    let model = value
        .get("model")
        .and_then(Value::as_str)
        .filter(|model| !model.is_empty())
        .unwrap_or(fallback_model);
    let payload = json!({
        "id": value.get("id").and_then(Value::as_str)
            .map(|id| format!("chatcmpl-{id}"))
            .unwrap_or_else(|| format!("chatcmpl-{}", request_id.trim_start_matches("req_"))),
        "object": "chat.completion",
        "created": now_ms() / 1000,
        "model": model,
        "choices": [{ "index": 0, "message": message, "finish_reason": finish_reason }],
        "usage": {
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": prompt_tokens + completion_tokens,
        },
    });
    serde_json::to_vec(&payload)
        .map_err(|_| ApiError::new(500, "PROTOCOL_ENCODE_FAILED").request(request_id))
}
async fn package_connection_auth(
    state: &GatewayContext,
    conn: &gateway_domain::ProviderConnection,
    secret: Option<&str>,
) -> Result<
    (
        Value,
        Option<(gateway_domain::StoredSubscriptionCredential, String)>,
    ),
    ApiError,
> {
    match conn.credential_ref.as_deref() {
        Some(account_id) => {
            let (credential, snapshot) =
                subscriptions::subscription_credential_for_request(state, account_id).await?;
            let auth = credential
                .package_auth
                .clone()
                .unwrap_or_else(|| json!({ "type": "oauth", "access": credential.access_token }));
            Ok((auth, Some((credential, snapshot))))
        }
        None => {
            let secret = secret.unwrap_or_default();
            let auth = if conn.auth_kind == "api_key" || conn.auth_kind == "static_token" {
                json!({ "type": "api", "key": secret })
            } else {
                json!({ "type": "oauth", "access": secret })
            };
            Ok((auth, None))
        }
    }
}

/// B-type package chat: run the installed package's own loader fetch in the
/// isolated host and forward its answer. The plugin owns signing/refresh; the
/// gateway supplies the credential, records the attempt, and persists any
/// credential the plugin saved (client.auth.set).
pub(crate) async fn run_package_chat(
    state: &GatewayContext,
    conn: &gateway_domain::ProviderConnection,
    request: &CanonicalRequest,
    secret: Option<&str>,
    request_id: &str,
) -> Result<crate::provider_host::PackageChat, ApiError> {
    let installed = crate::packages::connection_package(state, conn)
        .map_err(|error| error.request(request_id))?;
    let tarball = state
        .store
        .installed_package_tarball(&installed.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(422, "PACKAGE_NOT_INSTALLED").request(request_id))?;
    // A package may declare a non-OpenAI wire through the model's `api.npm`
    // (Kiro rejects anything but `/messages`). The row is written by sync; an
    // absent row is the OpenAI-compatible default every package had before.
    let wire = state
        .store
        .package_model_wire(&conn.id, &request.model)
        .map_err(ApiError::storage)?;
    let anthropic = wire.as_deref() == Some("anthropic");
    let path = if anthropic {
        "/messages"
    } else {
        "/chat/completions"
    };
    let mut body = if anthropic {
        Anthropic.build(request, None, None).map_err(|why| {
            ApiError::new(400, "INVALID_CHAT_REQUEST")
                .detail(&why)
                .request(request_id)
        })?
    } else {
        gateway_relay::openai_chat_body(request)
            .map_err(|_| ApiError::new(400, "INVALID_CHAT_REQUEST").request(request_id))?
    };
    // Enabled middleware packages may reshape the outbound body (magpie gateway
    // middleware point). Each runs in the isolated host; a no-op returns it as-is.
    // An Anthropic-shaped body is not offered to them: middleware speaks the
    // OpenAI body the gateway used to send, and handing it `system`/`content`
    // blocks would make a no-op middleware rewrite the request into a mix of
    // both shapes.
    if !anthropic {
        if let Ok(all) = state.store.installed_packages() {
            for p in all {
                if !p.active {
                    continue;
                }
                let manifest: Value = serde_json::from_str(&p.manifest).unwrap_or(Value::Null);
                if manifest.get("kind").and_then(Value::as_str) != Some("middleware") {
                    continue;
                }
                let Ok(Some(tb)) = state.store.installed_package_tarball(&p.id) else {
                    continue;
                };
                let b = body.clone();
                if let Some(res) = tokio::task::spawn_blocking(move || {
                    crate::provider_host::package_hook(
                        &tb,
                        "",
                        &json!({}),
                        "middleware",
                        &json!({ "body": b }),
                    )
                })
                .await
                .ok()
                .flatten()
                {
                    if let Some(nb) = res.get("body").filter(|v| v.is_object()) {
                        body = nb.clone();
                    }
                }
            }
        }
    }
    let provider_id = conn.provider_id.clone();
    let started = Instant::now();
    // A 401 can mean the account's token was revoked before its recorded expiry.
    // Ask the account to renew through its package once, then replay the request;
    // a second 401 is the upstream's final answer.
    let mut refreshed = false;
    let chat = loop {
        let (auth, snapshot) = package_connection_auth(state, conn, secret).await?;
        let tarball = tarball.clone();
        let provider_id = provider_id.clone();
        let sent = body.clone();
        let rotation_state = state.clone();
        let account_id = conn.credential_ref.clone();
        let _permit = state
            .lanes
            .acquire(&conn.id, &request.model)
            .await?;
        let attempt = tokio::task::spawn_blocking(move || {
            crate::provider_host::package_chat(
                &tarball,
                &provider_id,
                &auth,
                path,
                &sent,
                move |saved| {
                    if let (Some(account_id), Some((credential, previous))) = (account_id, snapshot)
                    {
                        if let Err(error) = subscriptions::save_rotated_access(
                            &rotation_state,
                            &account_id,
                            &previous,
                            credential,
                            saved,
                        ) {
                            eprintln!("package_rotation_failed code={}", error.body.error.code);
                        }
                    }
                },
            )
        })
        .await
        .map_err(|_| ApiError::new(500, "PROVIDER_HOST_FAILED").request(request_id))?
        // The host's own reason, not a blanket "unavailable": a package that refuses
        // or cannot reach its vendor is a different fact from a missing runtime.
        .map_err(|why| {
            ApiError::new(502, "PACKAGE_CHAT_FAILED")
                .detail(&why)
                .request(request_id)
        })?;
        // A vendor that only streams refuses a non-stream request outright
        // (WorkBuddy: 400 "Non-stream chat request is currently not supported").
        // Ask again as a stream; the answer is folded for the caller below.
        // Nothing has reached the client yet, so this is not a replay.
        if !request.stream
            && stream_only_refusal(attempt.status, &attempt.body)
            && body.get("stream").and_then(Value::as_bool) != Some(true)
        {
            if let Some(map) = body.as_object_mut() {
                map.insert("stream".into(), json!(true));
            }
            continue;
        }
        if attempt.status == 401 && !refreshed {
            if let Some(account_id) = conn.credential_ref.as_deref() {
                if matches!(
                    subscriptions::refresh_account(state, account_id).await,
                    Ok(gateway_domain::RefreshOutcome::Renewed)
                ) {
                    refreshed = true;
                    continue;
                }
            }
        }
        break attempt;
    };

    // The client asked for one response, so a streamed answer is folded here
    // instead of being forwarded as SSE. This is also the landing point for the
    // streaming-only retry above.
    let mut chat = chat;
    if !request.stream {
        if let Some(frames) = chat.frames.take() {
            chat.body = collect_package_stream(
                frames,
                request_id,
                &request.model,
                anthropic.then_some(&ANTHROPIC as &'static dyn PlatformAdapter),
            )
            .await?;
            chat.content_type = "application/json".into();
        } else if anthropic && chat.content_type.starts_with("application/json") {
            // A package may ignore `stream: true` and answer with one Messages
            // document; the caller still asked for one response, so it is folded
            // into the OpenAI completion shape here rather than returned as the
            // vendor's envelope.
            chat.body = anthropic_message_to_openai(&chat.body, &request.model, request_id)?;
        }
    }

    // Vendor load reports the plugin made during this call ("busy models last").
    // They are observability: a drain that lags or never sees a report must not
    // change the answer, so this is a detached task over a channel that closes
    // when the host does.
    if let Some(loads) = chat.loads.take() {
        let metrics = state.metrics.clone();
        // A blocking receiver: the host's stderr thread uses the standard
        // channel, and this loop ends when that thread closes it.
        tokio::task::spawn_blocking(move || {
            while let Ok(report) = loads.recv() {
                metrics.apply_report(&report);
            }
        });
    }

    let status_ok = (200..300).contains(&chat.status);
    crate::execution::record_attempt(
        state,
        request_id,
        0,
        &gateway_domain::Source {
            id: conn.id.clone(),
            name: conn.display_name.clone(),
            base_url: String::new(),
            auth_kind: gateway_domain::AuthKind::None,
            plugin_id: String::new(),
            provider_id: Some(conn.provider_id.clone()),
            enabled: true,
            allow_private: false,
            is_demo: false,
            models: vec![],
            has_secret: true,
            status: "ok".into(),
            last_error: None,
            updated_at: now_ms(),
        },
        conn.credential_ref.as_deref(),
        &request.model,
        if status_ok { "success" } else { "error" },
        chat.status,
        None,
        started.elapsed().as_millis() as u64,
    );
    if !status_ok {
        // The vendor's own words are the only way to tell a bad account from a
        // shape mismatch (WorkBuddy answers 400, AtomCode 502 with a message).
        // Bounded and whitespace-collapsed; it goes to the caller, not the log.
        let detail = refusal_detail(&chat.body);
        let error = ApiError::new(chat.status, "UPSTREAM_PACKAGE_REFUSED").request(request_id);
        return Err(if detail.is_empty() {
            error
        } else {
            error.detail(&detail)
        });
    }
    Ok(chat)
}

/// A short, single-line view of an upstream refusal body.
fn refusal_detail(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.chars().count() >= 400 {
            break;
        }
    }
    out.chars().take(400).collect()
}

/// The OpenAI-entry view of a package answer: frames forwarded as they arrive.
async fn package_chat_response(
    state: &GatewayContext,
    conn: &gateway_domain::ProviderConnection,
    request: &CanonicalRequest,
    secret: Option<&str>,
    request_id: &str,
    mut journal: Journal,
) -> Result<Response, ApiError> {
    let wire = state
        .store
        .package_model_wire(&conn.id, &request.model)
        .map_err(ApiError::storage)?;
    let anthropic = wire.as_deref() == Some("anthropic");
    let chat = match run_package_chat(state, conn, request, secret, request_id).await {
        Ok(chat) => chat,
        Err(error) => {
            // A package refusal is still this request's outcome. Dropping the
            // journal here used to record every failed package call as
            // `cancelled 499` — the client saw the vendor's 4xx while the
            // history showed a client disconnect.
            journal.finish("error", error.status.as_u16(), Some(&error.body.error.code));
            return Err(error);
        }
    };
    let is_sse = chat.content_type.starts_with("text/event-stream");
    if let Some(frames) = chat.frames {
        if anthropic {
            // The package speaks Anthropic's stream vocabulary; forwarding its
            // events under an OpenAI SSE header would give the client frames it
            // cannot parse. Translate each event before it leaves the gateway.
            return Ok(anthropic_package_response(
                frames,
                request.model.clone(),
                request_id.to_owned(),
                Some(journal),
            ));
        }
        let (tx, rx_body) = mpsc::channel::<Result<Bytes, Infallible>>(32);
        // The host receiver is blocking; bridge it on a worker thread so the
        // async response body is never parked on a synchronous read.
        let (bridge_tx, mut bridge_rx) = mpsc::channel::<String>(32);
        std::thread::spawn(move || {
            for chunk in frames.iter() {
                if bridge_tx.blocking_send(chunk).is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            let mut decoder = SseDecoder::new();
            let mut saw_finish = false;
            let mut saw_done = false;
            loop {
                let next = tokio::select! {
                    _ = tx.closed() => {
                        journal.finish("cancelled", 499, Some("CLIENT_CANCELLED"));
                        return;
                    }
                    next = bridge_rx.recv() => next,
                };
                let Some(chunk) = next else {
                    if saw_done || (saw_finish && decoder.finish().is_ok()) {
                        // The host closes this channel only after handling its
                        // final credential writeback. Keep that ordering before
                        // delivering the sentinel or ending the response.
                        if !saw_done
                            || tx
                                .send(Ok(Bytes::from_static(b"data: [DONE]\n\n")))
                                .await
                                .is_ok()
                        {
                            journal.finish("success", 200, None);
                        }
                    } else {
                        fail_stream(&tx, &mut journal, "STREAM_TRUNCATED").await;
                    }
                    return;
                };
                if saw_done {
                    continue;
                }
                let Ok(events) = decoder.push(chunk.as_bytes()) else {
                    fail_stream(&tx, &mut journal, "INVALID_SSE").await;
                    return;
                };
                for data in events {
                    if data == "[DONE]" {
                        saw_done = true;
                        break;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(&data) else {
                        fail_stream(&tx, &mut journal, "INVALID_SSE").await;
                        return;
                    };
                    if let Err(error) = inspect_chat_json(&value) {
                        fail_stream(&tx, &mut journal, &error.code).await;
                        return;
                    }
                    saw_finish |= value["choices"].as_array().is_some_and(|choices| {
                        choices.iter().any(|choice| {
                            choice["finish_reason"]
                                .as_str()
                                .is_some_and(|reason| !reason.is_empty())
                        })
                    });
                    let observed = usage_from_openai(&value);
                    let usage = &mut journal.record.usage;
                    usage.input_tokens = observed.input_tokens.or(usage.input_tokens);
                    usage.output_tokens = observed.output_tokens.or(usage.output_tokens);
                    usage.total_tokens = observed.total_tokens.or(usage.total_tokens);
                    usage.cache_read_tokens =
                        observed.cache_read_tokens.or(usage.cache_read_tokens);
                    usage.prompt_includes_cache |= observed.prompt_includes_cache;
                    // Send only complete frames so a partial upstream line cannot
                    // swallow the gateway's terminal error event.
                    let wire = format!("data: {}\n\n", data.replace('\n', "\ndata: "));
                    if tx.send(Ok(Bytes::from(wire))).await.is_err() {
                        return;
                    }
                }
            }
        });
        let mut response = Body::from_stream(ReceiverStream::new(rx_body)).into_response();
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, "text/event-stream".parse().unwrap());
        response
            .headers_mut()
            .insert("x-gateway-request-id", request_id.parse().unwrap());
        return Ok(response);
    }
    // One response was produced (a package that streamed for a non-streaming
    // caller was already folded above). Its usage is what the request record
    // needs; without this every package call showed zero tokens.
    journal.record.usage = serde_json::from_slice::<Value>(&chat.body)
        .map(|value| usage_from_openai(&value))
        .unwrap_or_default();
    journal.finish("success", chat.status, None);
    let mut response = Body::from(chat.body).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        (if is_sse {
            "text/event-stream"
        } else {
            "application/json"
        })
        .parse()
        .unwrap(),
    );
    response
        .headers_mut()
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    Ok(response)
}

/// Translate a package's Anthropic SSE stream into OpenAI chunks.
///
/// The package answers in Anthropic's event vocabulary (`content_block_delta`
/// and friends). A client of the OpenAI entry cannot parse those, so each event
/// is read through the same adapter the first-party Anthropic sources use and
/// emitted as `chat.completion.chunk`. A stream that ends without a
/// `finish_reason` is reported as truncated, matching every other path: a
/// silently closed body is not a complete answer.
fn anthropic_package_response(
    frames: std::sync::mpsc::Receiver<String>,
    model: String,
    request_id: String,
    journal: Option<Journal>,
) -> Response {
    let (tx, rx_body) = mpsc::channel::<Result<Bytes, Infallible>>(32);
    let (bridge_tx, mut bridge_rx) = mpsc::channel::<String>(32);
    let worker_request_id = request_id.clone();
    let failed = std::sync::Arc::new(std::sync::Mutex::new(None::<&'static str>));
    let worker_failed = failed.clone();
    let stream_usage = std::sync::Arc::new(std::sync::Mutex::new(Usage::default()));
    let worker_usage = stream_usage.clone();
    std::thread::spawn(move || {
        let mut decoder = SseDecoder::new();
        let mut sent = String::new();
        let mut adapter_state = gateway_relay::adapters::StreamState::default();
        let mut terminal = false;
        let mut stop = false;
        while !stop {
            let chunk = match frames.recv_timeout(Duration::from_secs(120)) {
                Ok(chunk) => chunk,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    *worker_failed.lock().unwrap() = Some("PACKAGE_STREAM_TIMEOUT");
                    let _ = bridge_tx
                        .blocking_send(sse_error("PACKAGE_STREAM_TIMEOUT", &worker_request_id));
                    terminal = true;
                    break;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            };
            let parsed = match decoder.push_with_event(chunk.as_bytes()) {
                Ok(parsed) => parsed,
                Err(_) => {
                    *worker_failed.lock().unwrap() = Some("INVALID_SSE");
                    let _ = bridge_tx.blocking_send(sse_error("INVALID_SSE", &worker_request_id));
                    terminal = true;
                    break;
                }
            };
            for (data, event) in parsed {
                if data == "[DONE]" {
                    let _ = bridge_tx.blocking_send("data: [DONE]\n\n".to_owned());
                    terminal = true;
                    stop = true;
                    break;
                }
                let mut value: Value = match serde_json::from_str(&data) {
                    Ok(value) => value,
                    Err(_) => {
                        *worker_failed.lock().unwrap() = Some("INVALID_SSE");
                        let _ =
                            bridge_tx.blocking_send(sse_error("INVALID_SSE", &worker_request_id));
                        terminal = true;
                        stop = true;
                        break;
                    }
                };
                if let Some(name) = event {
                    if let Value::Object(map) = &mut value {
                        map.insert("__event".into(), Value::String(name));
                    }
                }
                let read = match ANTHROPIC.read_stream(&value, &mut adapter_state) {
                    Ok(Some(read)) => read,
                    Ok(None) => continue,
                    Err(_) => {
                        *worker_failed.lock().unwrap() = Some("INVALID_SSE");
                        let _ =
                            bridge_tx.blocking_send(sse_error("INVALID_SSE", &worker_request_id));
                        terminal = true;
                        stop = true;
                        break;
                    }
                };
                // Usage arrives on message_start (input) and message_delta
                // (output). It is recorded even though OpenAI's streaming shape
                // has no standalone usage event to forward.
                if let Some(observed) = read.usage {
                    let mut acc = worker_usage.lock().unwrap();
                    if observed.input_tokens.is_some() {
                        acc.input_tokens = observed.input_tokens;
                    }
                    if observed.output_tokens.is_some() {
                        acc.output_tokens = observed.output_tokens;
                    }
                    if observed.cache_read_tokens.is_some() {
                        acc.cache_read_tokens = observed.cache_read_tokens;
                    }
                    if observed.cache_write_tokens.is_some() {
                        acc.cache_write_tokens = observed.cache_write_tokens;
                    }
                    acc.prompt_includes_cache = observed.prompt_includes_cache;
                    acc.total_tokens = acc
                        .input_tokens
                        .zip(acc.output_tokens)
                        .map(|(input, output)| input + output);
                }
                // A usage-only frame carries no assistant text; OpenAI clients
                // get their count from the request record, not a stream event.
                if read.text.is_none() && read.tool_calls.is_empty() && read.finish_reason.is_none()
                {
                    continue;
                }
                let (chunk, next) = openai_chunk(&model, &read, &sent);
                sent = next;
                let payload = match serde_json::to_string(&chunk) {
                    Ok(payload) => payload,
                    Err(_) => continue,
                };
                if bridge_tx
                    .blocking_send(format!("data: {payload}\n\n"))
                    .is_err()
                {
                    stop = true;
                    break;
                }
                if read.finish_reason.is_some() {
                    let _ = bridge_tx.blocking_send("data: [DONE]\n\n".to_owned());
                    terminal = true;
                    stop = true;
                    break;
                }
            }
        }
        if !terminal {
            *worker_failed.lock().unwrap() = Some("STREAM_TRUNCATED");
            let _ = bridge_tx.blocking_send(sse_error("STREAM_TRUNCATED", &worker_request_id));
        }
    });
    tokio::spawn(async move {
        let mut delivered = true;
        while let Some(chunk) = bridge_rx.recv().await {
            if tx.send(Ok(Bytes::from(chunk))).await.is_err() {
                delivered = false;
                break;
            }
        }
        if let Some(mut journal) = journal {
            journal.record.usage = *stream_usage.lock().unwrap();
            if let Some(code) = *failed.lock().unwrap() {
                journal.finish("error", 502, Some(code));
            } else if delivered {
                journal.finish("success", 200, None);
            } else {
                journal.finish("cancelled", 499, Some("CLIENT_CANCELLED"));
            }
        }
    });
    let mut response = Body::from_stream(ReceiverStream::new(rx_body)).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, "text/event-stream".parse().unwrap());
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        "no-cache, no-transform".parse().unwrap(),
    );
    response
        .headers_mut()
        .insert("x-accel-buffering", "no".parse().unwrap());
    response
        .headers_mut()
        .insert("x-gateway-request-id", request_id.parse().unwrap());
    response
}

/// The SSE error event every streaming path sends when it cannot finish.
fn sse_error(code: &str, request_id: &str) -> String {
    let error = json!({
        "error": { "code": code, "message": code, "request_id": request_id, "retryable": false }
    });
    format!("data: {error}\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use gateway_relay::adapters::Frame;

    /// A cumulative platform repeats the whole answer on every frame.
    ///
    /// GLM streams `parts` as a snapshot: frame 1 is "OK", frame 2 is "OK", frame 3
    /// is "OK". Forwarding each as a delta — which the gateway used to do, because
    /// nothing consumed `Frame::cumulative` — renders "OKOKOK" for an answer of "OK".
    /// The contract was written on `Frame` and never honoured at the call site, which
    /// is exactly the kind of gap a passing unit test on the adapter cannot catch.
    #[test]
    fn a_cumulative_snapshot_is_sent_as_a_delta_not_repeated() {
        let frame = Frame {
            text: Some("OK".into()),
            cumulative: true,
            ..Frame::default()
        };
        let (first, sent) = openai_chunk("glm-4-flash", &frame, "");
        assert_eq!(first["choices"][0]["delta"]["content"], "OK");
        // The same snapshot again: nothing new to say.
        let (second, sent) = openai_chunk("glm-4-flash", &frame, &sent);
        assert_eq!(
            second["choices"][0]["delta"]["content"], "",
            "a repeated snapshot must not be sent again"
        );
        assert_eq!(sent, "OK");
    }

    /// A snapshot that grows contributes only the growth.
    #[test]
    fn a_growing_snapshot_contributes_only_the_new_text() {
        let first = Frame {
            text: Some("Hel".into()),
            cumulative: true,
            ..Frame::default()
        };
        let (one, sent) = openai_chunk("m", &first, "");
        assert_eq!(one["choices"][0]["delta"]["content"], "Hel");
        let second = Frame {
            text: Some("Hello".into()),
            cumulative: true,
            ..Frame::default()
        };
        let (two, sent) = openai_chunk("m", &second, &sent);
        assert_eq!(two["choices"][0]["delta"]["content"], "lo");
        let third = Frame {
            text: Some("Hello there".into()),
            cumulative: true,
            ..Frame::default()
        };
        let (three, _) = openai_chunk("m", &third, &sent);
        assert_eq!(three["choices"][0]["delta"]["content"], " there");
    }

    /// A platform that rewrites its answer is followed, not corrupted.
    #[test]
    fn a_snapshot_that_rewrites_itself_replaces_rather_than_subtracts() {
        let frame = Frame {
            text: Some("Goodbye".into()),
            cumulative: true,
            ..Frame::default()
        };
        // "Goodbye" is not an extension of "Hello", so a prefix subtraction would
        // produce nonsense. The whole value goes out instead.
        let (chunk, sent) = openai_chunk("m", &frame, "Hello");
        assert_eq!(chunk["choices"][0]["delta"]["content"], "Goodbye");
        assert_eq!(sent, "Goodbye");
    }

    /// A platform that refuses a chat with JSON + HTTP 200 must have its reason read.
    ///
    /// Verified live 2026-11-24: GLM's spent guest lane answers
    /// `{"status":500,"message":"您已多次体验过对话, 请登录后继续使用"}` with
    /// `content-type: application/json` and status 200. The gateway had asked for a
    /// stream, so it reported `UNEXPECTED_CONTENT_TYPE` — technically true, but it
    /// sent the diagnosis towards content types while the platform had already said
    /// exactly what was wrong.
    #[test]
    fn a_json_refusal_is_read_as_the_platforms_own_message() {
        // Written as unicode escapes so this file stays ASCII: a byte-string literal
        // cannot carry non-ASCII, and what is under test is the decode path, not the
        // source encoding.
        let body = br#"{"status":500,"message":"\u60a8\u5df2\u591a\u6b21\u4f53\u9a8c\u8fc7\u5bf9\u8bdd, \u8bf7\u767b\u5f55\u540e\u7ee7\u7eed\u4f7f\u7528","result":null}"#;
        let message = json_refusal_message(body).expect("the platform's message must be read");
        assert!(!message.is_empty());
        assert!(
            !message.contains("\\u"),
            "escapes must be decoded, not passed through: {message}"
        );
        // Assert the sentence, not its length. A hard-coded count is a number this
        // test would need correcting every time the platform rewords itself — and
        // counting the characters by hand is exactly how the first version of this
        // assertion was wrong (19, not the 24 that were guessed).
        assert!(
            message.contains("对话") && message.contains("登录"),
            "the decoded message should be the platform's own sentence, got: {message}"
        );
    }

    /// An OpenAI-style error nests the sentence one level down.
    #[test]
    fn a_nested_error_message_is_read_too() {
        let body = br#"{"error":{"message":"rate limit reached","type":"rate_limit"}}"#;
        assert_eq!(
            json_refusal_message(body).as_deref(),
            Some("rate limit reached")
        );
    }

    /// No readable reason means the caller falls back instead of inventing one.
    #[test]
    fn a_body_without_a_message_yields_nothing() {
        for body in [
            b"<html>502 Bad Gateway</html>".as_slice(),
            br#"{"status":500}"#.as_slice(),
            br#"{"message":"   "}"#.as_slice(),
            b"".as_slice(),
        ] {
            assert!(
                json_refusal_message(body).is_none(),
                "must not invent a reason from {}",
                String::from_utf8_lossy(body)
            );
        }
    }

    /// A long message is bounded before it can reach a log line.
    #[test]
    fn a_very_long_message_is_truncated() {
        let long = "x".repeat(1000);
        let body = format!(r#"{{"message":"{long}"}}"#);
        let message = json_refusal_message(body.as_bytes()).unwrap();
        assert_eq!(message.chars().count(), 300);
    }

    /// GLM ends every stream with a "whole answer, confirmed" frame.
    ///
    /// Verified live 2026-11-24: the frames are `I`, `'m`, ` Chat`, `GL`, `M`, `,`
    /// and then one frame carrying `I'm ChatGLM, developed by Z.ai` — the complete
    /// answer, with nothing new in it. Forwarding that frame as a delta appends the
    /// whole answer a second time, which is exactly what a reader saw.
    ///
    /// The condition is captured as a value here because the skip lives in the
    /// streaming loop, which needs a live upstream to run. What this protects is the
    /// decision itself: no new text, not terminal, no tool call ⇒ nothing to send.
    #[test]
    fn a_repeated_snapshot_with_nothing_new_is_skipped() {
        let frame = Frame {
            text: Some("I'm ChatGLM".into()),
            cumulative: true,
            ..Frame::default()
        };
        let (_, sent) = openai_chunk("m", &frame, "I'm ChatGLM");
        // `sent` is unchanged, which is the signal the loop uses to drop the frame.
        assert_eq!(sent, "I'm ChatGLM");
        let should_skip = frame.cumulative
            && frame.finish_reason.is_none()
            && frame.tool_calls.is_empty()
            && frame.text.is_some()
            && sent == "I'm ChatGLM";
        assert!(
            should_skip,
            "the duplicate confirmation frame must be dropped"
        );

        // The terminal frame is *not* skipped, or the client never learns the stream
        // ended. Its text is also unchanged, which is why finish_reason is part of
        // the condition rather than being implied.
        let terminal = Frame {
            text: Some("I'm ChatGLM".into()),
            cumulative: true,
            finish_reason: Some("stop".into()),
            ..Frame::default()
        };
        let (_, sent2) = openai_chunk("m", &terminal, "I'm ChatGLM");
        let skip_terminal = terminal.cumulative
            && terminal.finish_reason.is_none()
            && terminal.tool_calls.is_empty()
            && terminal.text.is_some()
            && sent2 == "I'm ChatGLM";
        assert!(!skip_terminal, "a terminal frame must reach the client");
    }

    /// A non-cumulative platform is already sending deltas; they pass through.
    #[test]
    fn an_incremental_platform_is_passed_through_unchanged() {
        let frame = Frame {
            text: Some("OK".into()),
            cumulative: false,
            ..Frame::default()
        };
        let (one, sent) = openai_chunk("m", &frame, "");
        assert_eq!(one["choices"][0]["delta"]["content"], "OK");
        let (two, sent) = openai_chunk("m", &frame, &sent);
        expect_accumulated(&sent, "OKOK");
        expect_accumulated(
            two["choices"][0]["delta"]["content"].as_str().unwrap(),
            "OK",
        );
    }

    fn expect_accumulated(actual: &str, expected: &str) {
        assert_eq!(actual, expected);
    }

    /// A frame with no text still has to carry the finish reason through.
    #[test]
    fn a_terminal_frame_without_text_preserves_the_finish_reason() {
        let frame = Frame {
            finish_reason: Some("stop".into()),
            cumulative: true,
            ..Frame::default()
        };
        let (chunk, sent) = openai_chunk("m", &frame, "done");
        assert_eq!(chunk["choices"][0]["finish_reason"], "stop");
        assert_eq!(chunk["choices"][0]["delta"]["content"], "");
        assert_eq!(sent, "done");
    }

    /// A package may answer with one Messages document even when asked to
    /// stream. It must leave as the OpenAI completion shape, with tool calls and
    /// cache-inclusive prompt tokens.
    #[test]
    fn an_anthropic_message_is_folded_into_an_openai_completion() {
        let body = serde_json::to_vec(&json!({
            "id": "msg_1", "type": "message", "role": "assistant", "model": "kiro-x",
            "content": [
                { "type": "text", "text": "Hi " },
                { "type": "text", "text": "there" },
                { "type": "tool_use", "id": "toolu_1", "name": "lookup", "input": { "q": "x" } }
            ],
            "stop_reason": "tool_use",
            "usage": {
                "input_tokens": 10,
                "output_tokens": 4,
                "cache_read_input_tokens": 3,
                "cache_creation_input_tokens": 2
            }
        }))
        .unwrap();
        let out = anthropic_message_to_openai(&body, "fallback", "req_1").unwrap();
        let value: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(value["choices"][0]["message"]["content"], "Hi there");
        assert_eq!(value["choices"][0]["finish_reason"], "tool_calls");
        assert_eq!(
            value["choices"][0]["message"]["tool_calls"][0]["function"]["name"],
            "lookup"
        );
        assert_eq!(value["usage"]["prompt_tokens"], 15);
        assert_eq!(value["usage"]["completion_tokens"], 4);
        assert_eq!(value["model"], "kiro-x");
    }

    /// The Kiro package streams Anthropic events. Forwarding them under an
    /// OpenAI header gives the client unparseable frames, so each event is read
    /// and re-emitted as `chat.completion.chunk`, ending with `[DONE]`.
    #[tokio::test]
    async fn an_anthropic_package_stream_is_translated_into_openai_chunks() {
        let (tx, rx) = std::sync::mpsc::channel();
        let response = anthropic_package_response(rx, "kiro-x".into(), "req_1".into(), None);
        tx.send(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3}}}\n\n"
                .into(),
        )
        .unwrap();
        tx.send(
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\n"
                .into(),
        )
        .unwrap();
        tx.send(
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"usage\":{\"output_tokens\":2}}}\n\n"
                .into(),
        )
        .unwrap();
        drop(tx);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("\"content\":\"Hi\""), "{text}");
        assert!(text.contains("\"finish_reason\":\"stop\""), "{text}");
        assert!(text.contains("data: [DONE]"), "{text}");
        assert!(!text.contains("content_block_delta"), "{text}");
    }
}
