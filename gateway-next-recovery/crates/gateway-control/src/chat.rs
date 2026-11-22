use crate::aggregate::{AggregateError, StreamAggregator, INVALID_SSE, STREAM_TRUNCATED};
use crate::{adjust, pool, sources, subscriptions, ApiError, GatewayContext};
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
use gateway_domain::{new_id, now_ms, CanonicalRequest, RequestRecord, SourceRecord, Usage};
use gateway_relay::{
    inspect_chat_completion, inspect_chat_json, usage_from_openai, validate_request, SseDecoder,
};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

const BODY_LIMIT: usize = 8 * 1024 * 1024;

pub async fn chat(
    State(state): State<GatewayContext>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let started = crate::reqlog::Stopwatch::start();
    // Read the attribution recorded by the client-key layer, then hand the
    // untouched request to the JSON extractor.
    let key_id = request
        .extensions()
        .get::<crate::attribution::ClientIdentity>()
        .map(|identity| identity.key_id.clone());
    let body: Result<Json<CanonicalRequest>, JsonRejection> =
        Json::<CanonicalRequest>::from_request(request, &state).await;
    let request = match body {
        Ok(Json(request)) => request,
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
    match execute_attributed(state, request, key_id).await {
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
            Err(error)
        }
    }
}

struct Journal {
    state: GatewayContext,
    source_snapshot: SourceRecord,
    record: RequestRecord,
    start: Instant,
    finished: bool,
    /// Released when the journal is dropped, which is the same point that
    /// settles the record. Keeping the two together is what stops the in-flight
    /// gauge from drifting: every path that ends a request ends here.
    _occupancy: crate::metrics::InFlightGuard,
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
        // One structured line per completed call, carrying the same request id
        // the client saw. Only allowlisted fields are emitted.
        crate::reqlog::emit(&crate::reqlog::RequestLog {
            request_id: &self.record.id,
            route: "/v1/chat/completions",
            method: "POST",
            status: http_status,
            error_code: error,
            key_id: self.record.key_id.as_deref(),
            source_id: Some(&self.record.source_id),
            model: Some(&self.record.model),
            stream: Some(self.record.stream),
            duration_ms: self.record.duration_ms,
        });
        if self.state.store.record(&self.record).is_err() {
            eprintln!("request_record_persist_failed id={}", self.record.id);
        }
        if status == "success" {
            let _ = self.state.store.set_source_status_if_current(
                &self.source_snapshot,
                "verified",
                None,
            );
        } else if status == "error" {
            let code = error.unwrap_or("UPSTREAM_ERROR");
            let health = if http_status == 401 || http_status == 403 {
                "auth_error"
            } else {
                "error"
            };
            let _ = self.state.store.set_source_status_if_current(
                &self.source_snapshot,
                health,
                Some(code),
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

async fn execute_attributed(
    state: GatewayContext,
    mut request: CanonicalRequest,
    key_id: Option<String>,
) -> Result<Response, ApiError> {
    validate_request(&request).map_err(|_| ApiError::new(400, "INVALID_CHAT_REQUEST"))?;
    // One shared resolver for both entry protocols: explicit `model@source`,
    // unambiguous direct match, or an explicit alias route. Ambiguity is an
    // error, never an automatic pick.
    let (record, model) = crate::routes::select_source(&state, &request.model)?;
    // Destination, auth and credential must come from one atomic store snapshot.
    let source = record.source.clone();
    if !source.enabled || !source.models.iter().any(|candidate| candidate == &model) {
        return Err(ApiError::new(409, "SOURCE_CHANGED"));
    }
    // Pin the configuration revision the routing decision was made against:
    // a later credential resolution must prove it is still the same config.
    let revision = state
        .store
        .probe_source(&source.id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "SOURCE_NOT_FOUND"))?
        .revision;
    // A source bound to an adapter this build no longer ships must not be
    // forwarded through a different adapter just because one is available.
    request.model = model;
    sources::validate_chat(&state, &source, &request)?;
    let profile = sources::transport_profile(&state, &source)?;
    // The adapter that owns this platform's protocol, if any. Read once: it
    // decides both the body shape (in the relay) and how a stream frame is read.
    let adapter = profile.adapter.and_then(gateway_relay::adapters::builtin);
    // A streaming-only upstream cannot answer a single-shot request: send it a stream
    // and aggregate the frames into the shape the client asked for.
    //
    // `eof_completes_stream` is deliberately **not** part of this decision. It says
    // "the stream ending is the terminal signal" (AWS Event Stream has no `[DONE]`),
    // which is a fact about reading frames, not a reason to aggregate. Including it
    // made every GLM/Kiro request aggregate — so a client that asked for a stream got
    // a single JSON body back, and `stream: true` silently meant `stream: false`.
    let aggregate = !request.stream
        && sources::runnable_plugin(&state, &source.plugin_id, 503)
            .map(|descriptor| descriptor.capabilities.streaming_only)
            .unwrap_or(false);
    let mut upstream_request = request.clone();
    // A streaming-only platform must be asked for a stream even when the caller wants
    // one answer; the aggregation below assembles it.
    if aggregate || adapter.is_some_and(|adapter| adapter.eof_completes_stream()) {
        upstream_request.stream = true;
    }
    let request_id = new_id("req_");
    // Counted from here, because this is where the gateway commits to actually
    // calling this model: routing is resolved, the source is enabled and the
    // credential is about to be fetched.
    let occupancy = state.metrics.enter(&request.model);
    let mut journal = Journal {
        state: state.clone(),
        source_snapshot: SourceRecord {
            source: record.source.clone(),
            encrypted_secret: record.encrypted_secret.clone(),
        },
        start: Instant::now(),
        finished: false,
        record: RequestRecord {
            id: request_id.clone(),
            source_id: source.id.clone(),
            model: request.model.clone(),
            key_id: key_id.clone(),
            status: "running".into(),
            status_code: 200,
            error_code: None,
            stream: request.stream,
            ttfb_ms: None,
            duration_ms: 0,
            usage: Usage::default(),
            created_at: now_ms(),
        },
        _occupancy: occupancy,
    };
    // Task platforms (an agent session that must be polled) have a different
    // response lifecycle from a request/stream. Handle them before entering the
    // normal upstream loop so neither path has to special-case the other.
    if let Some(adapter) = adapter.filter(|adapter| adapter.is_task()) {
        let bound = subscriptions::bound_credential(&state, &source.id, revision).await?;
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
                let text = result.get("text").and_then(Value::as_str).unwrap_or("");
                journal.record.usage = Usage::default();
                journal.finish("success", 200, None);
                return Ok(task_response(text, &request_id));
            }
            Err(error) => {
                journal.finish("error", error.status, Some(&error.code));
                return Err(ApiError::from(error).request(&request_id));
            }
        }
    }
    // Multi-hop platforms own their whole HTTP sequence (DeepSeek: token/
    // session/PoW/patch; Kuku: two id allocations + sendmsg + SSE). Like a task
    // they return one assembled JSON, never a replayable stream.
    if adapter
        .is_some_and(|adapter| matches!(adapter.id(), "deepseek" | "kuku" | "qoder" | "monkeycode"))
    {
        let bound = subscriptions::bound_credential(&state, &source.id, revision).await?;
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
                    .run_qoder(&source, &request, bound.secret.as_deref())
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
                journal.finish("success", 200, None);
                return Ok(json_response(value, &request_id));
            }
            Err(error) => {
                journal.finish("error", error.status, Some(&error.code));
                return Err(ApiError::from(error).request(&request_id));
            }
        }
    }
    // At most one authenticated retry, and only for sources backed by a
    // subscription account whose token expired mid-flight: a 401 proves the
    // upstream did not execute the request (no double billing), and nothing
    // has been sent to the client yet (nothing to replay).
    //
    // The credential is re-resolved through `bound_credential`, which fails
    // closed if the source configuration changed while the first attempt was
    // in flight — otherwise a new account's token could be sent to the old
    // destination.
    let mut retried_auth = false;
    let mut cooled_accounts: Vec<String> = Vec::new();
    // Per-source request adjustments, read once. They are configuration, so a
    // change mid-request would be a revision change and is caught below.
    let adjustments = adjust::rules_for(&state, &source.id);
    let upstream = loop {
        let bound = subscriptions::bound_credential(&state, &source.id, revision).await?;
        let mut attempt_adjusted: Vec<adjust::Applied> = Vec::new();
        let send = state.relay.send_with_profile_and_body(
            &source,
            &upstream_request,
            bound.secret.as_deref(),
            &profile,
            |body| {
                attempt_adjusted = adjust::apply(body, &adjustments);
            },
        );
        match send.await {
            Ok(response) => {
                // One line per request that was actually modified. Silent
                // rewriting would make a source's behaviour impossible to
                // explain later, and the structured request log has a fixed
                // field list that must not grow for a diagnostic detail.
                if !attempt_adjusted.is_empty() {
                    let fields: Vec<&str> = attempt_adjusted
                        .iter()
                        .map(|applied| applied.field.as_str())
                        .collect();
                    eprintln!(
                        "request_adjusted request_id={} source={} fields={}",
                        request_id,
                        source.id,
                        fields.join(",")
                    );
                }
                // A success clears any cooldown this account was carrying, so a
                // recovered account returns to the pool immediately instead of
                // waiting out a stale timer.
                if let Some(account_id) = bound.account_id.as_deref() {
                    let _ = state.store.clear_account_cooldown(&source.id, account_id);
                }
                break response;
            }
            Err(error) => {
                let cause = pool::CooldownCause::from_code(&error.code);
                // Cool the account that just failed so the next request skips it.
                // A transport blip is not the account's fault, so it never
                // triggers a cooldown: marking an account down for the network
                // would take a working account out of rotation.
                if let Some(account_id) = bound.account_id.as_deref() {
                    if !matches!(cause, pool::CooldownCause::Transient) {
                        let until = now_ms() + cause.duration_ms(cooled_accounts.len() as u32);
                        let _ = state.store.set_account_cooldown(
                            &source.id,
                            account_id,
                            until,
                            cause.code(),
                        );
                    }
                    cooled_accounts.push(account_id.to_owned());
                }
                // Whether a second attempt is even possible. A stream that has
                // already started is never replayed (REQUIREMENTS §9), and a
                // request that is not account-related cannot be fixed by
                // changing accounts.
                let account_related = matches!(
                    cause,
                    pool::CooldownCause::RateLimited
                        | pool::CooldownCause::Quota
                        | pool::CooldownCause::Credential
                );
                let pool_has_more = state
                    .store
                    .source_accounts(&source.id)
                    .map(|ids| ids.len() > cooled_accounts.len())
                    .unwrap_or(false);
                // At this point only the upstream's response *headers* have been
                // awaited: no body byte has reached the client, streaming or not.
                // So rotating accounts is safe even for a stream request, and
                // skipping it would waste a perfectly good second account.
                // REQUIREMENTS §9 forbids replaying a stream that has started
                // *emitting* — that happens later, in the body-forwarding loop,
                // which never retries.
                if !account_related {
                    journal.finish("error", error.status, Some(&error.code));
                    return Err(ApiError::from(error).request(&request_id));
                }
                // The configuration must still be the one the routing decision
                // was made against; otherwise the retry's premise is gone.
                let current = state
                    .store
                    .probe_source(&source.id)
                    .map_err(ApiError::storage)?
                    .ok_or_else(|| ApiError::new(409, "SOURCE_CHANGED"))?;
                if current.revision != revision {
                    journal.finish("error", 409, Some("SOURCE_CHANGED"));
                    return Err(ApiError::new(409, "SOURCE_CHANGED").request(&request_id));
                }
                if pool_has_more {
                    // Rotate to the next account. Cheapest fix for a spent
                    // account and the reason the pool exists.
                    continue;
                }
                // The pool is exhausted. For a refused credential, one refresh
                // of the current account is still worth trying before failing.
                let can_refresh = !retried_auth && cause == pool::CooldownCause::Credential;
                retried_auth = true;
                if !can_refresh || !subscriptions::refresh_from_401(&state, &source.id).await? {
                    journal.finish("error", error.status, Some(&error.code));
                    return Err(ApiError::from(error).request(&request_id));
                }
                continue;
            }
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
    if upstream_request.stream && !upstream_is_sse && !adapter_accepts
        || !upstream_request.stream && !mime.starts_with("application/json") && !adapter_accepts
    {
        journal.finish("error", 502, Some("UNEXPECTED_CONTENT_TYPE"));
        return Err(ApiError::new(502, "UNEXPECTED_CONTENT_TYPE").request(&request_id));
    }
    if aggregate {
        return aggregate_stream(state, journal, upstream, request_id, &request, adapter).await;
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
                        return Err(ApiError::new(502, "RESPONSE_TOO_LARGE").request(&request_id));
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                _ => {
                    journal.finish("error", 502, Some("UPSTREAM_READ_FAILED"));
                    return Err(ApiError::new(502, "UPSTREAM_READ_FAILED").request(&request_id));
                }
            }
        }
        let value: Value = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(_) => {
                journal.finish("error", 502, Some("INVALID_UPSTREAM_JSON"));
                return Err(ApiError::new(502, "INVALID_UPSTREAM_JSON").request(&request_id));
            }
        };
        if let Err(error) = inspect_chat_completion(&value) {
            journal.finish("error", error.status, Some(&error.code));
            return Err(ApiError::from(error).request(&request_id));
        }
        journal.record.usage = usage_from_openai(&value);
        journal.finish("success", 200, None);
        // Return original bytes, including provider extensions and exact numeric
        // values/formatting; inspection is not a response transformation.
        let mut response = Body::from(body).into_response();
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        response
            .headers_mut()
            .insert("x-gateway-request-id", request_id.parse().unwrap());
        return Ok(response);
    }
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(8);
    tokio::spawn(async move {
        let mut stream = upstream.bytes_stream();
        let mut decoder = SseDecoder::new();
        let mut wire_buffer = Vec::new();
        let mut saw_completion = false;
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
                    Some(adapter) => match adapter.read(&value) {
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
                            openai_chunk(&request.model, &read)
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
                // Send the **translated** frame, not the upstream's own text. Passing
                // `frame` through here was the actual leak: the adapter branch above
                // built an OpenAI chunk and this line then shipped the platform's own
                // bytes, so a client received GLM `parts` snapshots under a
                // `text/event-stream` header and could not parse a single one.
                //
                // A passthrough frame is forwarded byte-for-byte (the decoder already
                // joined multi-line `data:` fields), so provider extensions and exact
                // formatting survive unchanged.
                let payload = match adapter {
                    Some(_) => serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned()),
                    None => frame.clone(),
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
    Ok(response)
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
fn openai_chunk(model: &str, read: &gateway_relay::adapters::Frame) -> Value {
    let delta = if read.tool_calls.is_empty() {
        json!({ "content": read.text.clone().unwrap_or_default() })
    } else {
        json!({
            "content": read.text.clone(),
            "tool_calls": read.tool_calls,
        })
    };
    json!({
        "object": "chat.completion.chunk",
        "model": model,
        "choices": [{
            "index": 0,
            "delta": delta,
            "finish_reason": read.finish_reason,
        }],
    })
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
    canonical: &CanonicalRequest,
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
                            canonical,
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
                                        canonical,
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
                                    canonical,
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
        if let Some(error) = push_frames(&mut aggregator, &frames, adapter, canonical) {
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
    let message = if answer.tool_calls.is_empty() {
        json!({"role": "assistant", "content": answer.text})
    } else {
        json!({
            "role": "assistant",
            "content": if answer.text.is_empty() { Value::Null } else { Value::String(answer.text) },
            "tool_calls": answer.tool_calls,
        })
    };
    let payload = json!({
        "id": if answer.id.is_empty() {
            format!("chatcmpl-{}", request_id.trim_start_matches("req_"))
        } else {
            answer.id
        },
        "object": "chat.completion",
        "created": answer.created,
        "model": if answer.model.is_empty() { journal.record.model.clone() } else { answer.model },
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
    });
    journal.record.usage = answer.usage;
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
    canonical: &CanonicalRequest,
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
                match adapter.read(&value) {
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
        let _ = canonical;
    }
    None
}
