//! One upstream attempt policy for both client entry protocols.
//!
//! The OpenAI and Anthropic entry points used to carry separate retry loops.
//! They drifted: the OpenAI one rotated through the account pool and recorded
//! cooldowns, while the Anthropic one only refreshed a rejected token. The same
//! source therefore behaved differently depending on which endpoint the client
//! used — a difference nobody could see from the console.
//!
//! G6 retired the legacy source pool, so the shared policy is now one attempt per
//! connection plus a rest on account-shaped failures, followed by a move to the
//! next configured candidate when the failure was about *this member* rather than
//! about the request. Bytes that already reached the client are never replayed:
//! the decision to fail over is taken before the response body is read.
use crate::{pool, subscriptions, ApiError, GatewayContext};
use gateway_domain::{now_ms, CanonicalRequest, RequestAttempt};
use gateway_relay::TransportProfile;
use std::time::Instant;

/// A response that actually came back.
///
/// Attempt history is not returned yet: the request log is still one record per
/// request, and adding fields here before the ledger exists would be dead code.
pub(crate) struct UpstreamCall {
    pub response: reqwest::Response,
}

/// A failed attempt that carries the one fact the caller needs to decide whether
/// the next candidate may be tried.
///
/// `failover_eligible` is the whole point of this type. A 429, a transport
/// failure or a rejected credential says something about *this member*; another
/// member may answer. A refused body or a blocked redirect says something about
/// *the request*; replaying it against every member only multiplies the same
/// rejection and delays the honest error the operator needs.
pub(crate) struct FailedAttempt {
    pub api: ApiError,
    pub failover_eligible: bool,
}

impl FailedAttempt {
    pub(crate) fn new(api: ApiError, failover_eligible: bool) -> Self {
        Self {
            api,
            failover_eligible,
        }
    }
}

/// Whether this failure justifies trying the next configured candidate.
///
/// The relay's own `retryable` flag is authoritative — it knows whether the
/// upstream could have executed the request. Two codes are added because they
/// describe the *account*, not the request, and the relay marks both final:
/// a rejected credential (another account of the same platform may work) and a
/// plan that does not serve this model (another member may).
pub(crate) fn failover_eligible(api: &ApiError) -> bool {
    api.body.error.retryable
        || matches!(
            api.body.error.code.as_str(),
            "upstream_authentication_failed"
                | "upstream_model_unserved"
                | "upstream_quota_exhausted"
        )
}

/// Persist one attempt. A ledger write failure must not change the request's
/// outcome: the attempt already happened, and the caller still needs its response
/// or error. The storage layer reports the failure through the request log path
/// separately; this is best-effort observability.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_attempt(
    state: &GatewayContext,
    request_id: &str,
    position: u32,
    source: &gateway_domain::Source,
    account_id: Option<&str>,
    model: &str,
    status: &str,
    status_code: u16,
    error_code: Option<&str>,
    duration_ms: u64,
) {
    let _ = state.store.record_attempt(&RequestAttempt {
        request_id: request_id.to_owned(),
        position,
        source_id: source.id.clone(),
        account_id: account_id.map(str::to_owned),
        model: model.to_owned(),
        status: status.to_owned(),
        status_code,
        error_code: error_code.map(str::to_owned),
        duration_ms,
        created_at: now_ms(),
    });
}

/// One attempt for a connection-owned credential.
///
/// A connection names exactly one implementation and one credential source, so
/// there is no pool rotation here. What *is* recorded is the cooldown: without it
/// a member that just answered 429 was picked again by the very next request — a
/// group strategy that skips a resting member needs a resting member to exist.
/// Cooldown is per (connection, model) and advisory.
///
/// A rejected credential gets exactly one renewal: only a connection-owned
/// account can be refreshed, and the vendor may rotate a token before its stated
/// expiry. The earlier code looked for a 401 on the *response*, but the relay
/// turns every non-2xx into an error before returning, so that branch could
/// never run — the refresh never happened at all. It is handled on the error
/// path now, where a 401 actually arrives.
///
/// `position` is the request-wide attempt number. It is shared across candidates
/// so the attempt ledger is one increasing sequence per request, not one
/// sequence per member.
pub(crate) async fn send_connection_once(
    state: &GatewayContext,
    source: &gateway_domain::Source,
    request: &CanonicalRequest,
    profile: &TransportProfile,
    credential: (Option<&str>, Option<&str>),
    request_id: &str,
    position: &mut u32,
) -> Result<UpstreamCall, FailedAttempt> {
    let (secret, account_id) = credential;
    let started = Instant::now();
    let mut record = |status: &str, status_code: u16, error_code: Option<&str>| {
        record_attempt(
            state,
            request_id,
            *position,
            source,
            None,
            &request.model,
            status,
            status_code,
            error_code,
            started.elapsed().as_millis() as u64,
        );
        *position = position.saturating_add(1);
    };
    let _permit = state
        .lanes
        .acquire(&source.id, &request.model)
        .await
        .map_err(|api| FailedAttempt::new(api.request(request_id), false))?;
    let send = state
        .relay
        .send_with_profile_and_body(source, request, secret, profile, |_| {});
    let result = match state.first_byte.duration() {
        Some(timeout) => match tokio::time::timeout(timeout, send).await {
            Ok(result) => result,
            Err(_) => {
                // `timeout` drops the in-flight relay future here. At this point
                // no `reqwest::Response` exists, so there is no body/response
                // handle to close explicitly. Dropping the future is the
                // cancellation boundary exposed by reqwest/hyper; this branch
                // does not claim to synchronously await the transport's lower
                // level socket close. The attempt is never reused, and `_permit`
                // is dropped before the next candidate is attempted.
                state.metrics.record_first_byte_timeout();
                let api = ApiError::new(504, "UPSTREAM_FIRST_BYTE_TIMEOUT").request(request_id);
                record("error", 504, Some("UPSTREAM_FIRST_BYTE_TIMEOUT"));
                return Err(FailedAttempt::new(api, true));
            }
        },
        None => send.await,
    };
    match result {
        Ok(response) => {
            record("success", response.status().as_u16(), None);
            rest_connection(state, &source.id, &request.model, None);
            Ok(UpstreamCall { response })
        }
        Err(error) => {
            let mut retryable = error.retryable;
            let mut api: ApiError = error.into();
            // One renewal, and only for a credential the gateway holds. A direct
            // API key cannot be refreshed, so that case falls through unchanged.
            let refreshed = if api.body.error.code == "upstream_authentication_failed" {
                refresh_attempt_account(state, account_id).await
            } else {
                None
            };
            if let Some(fresh) = refreshed {
                let retried = state
                    .relay
                    .send_with_profile_and_body(source, request, Some(&fresh), profile, |_| {})
                    .await;
                match retried {
                    Ok(response) => {
                        record("success", response.status().as_u16(), None);
                        rest_connection(state, &source.id, &request.model, None);
                        return Ok(UpstreamCall { response });
                    }
                    Err(second) => {
                        retryable = second.retryable;
                        api = second.into();
                    }
                }
            }
            record("error", api.status.as_u16(), Some(&api.body.error.code));
            rest_connection(
                state,
                &source.id,
                &request.model,
                Some(&api.body.error.code),
            );
            // A fresh retry that was *not* a 401 keeps the relay's own verdict;
            // a still-failing credential stays eligible so the next account of
            // the same platform can be tried.
            let eligible = failover_eligible(&api) || retryable;
            Err(FailedAttempt::new(api.request(request_id), eligible))
        }
    }
}

/// Record, or clear, a connection's cooldown for one model.
///
/// `None` means the attempt succeeded: the cooldown is cleared so a recovered
/// member returns immediately instead of waiting out a stale timer. A failure
/// whose cause is the *request* — a rejected body, a blocked redirect — does not
/// cool the connection at all: those are configuration or client problems, and
/// resting the account for them would take a working member out of rotation for
/// no reason.
fn rest_connection(
    state: &GatewayContext,
    connection_id: &str,
    model: &str,
    error_code: Option<&str>,
) {
    let Some(code) = error_code else {
        let _ = state.store.clear_connection_cooldown(connection_id, model);
        return;
    };
    // The classifier is an allow-list, not a deny-list. A code this build does
    // not know might describe the account (a vendor's own rate-limit wording) or
    // the request (a shape we got wrong); resting on the second would take a
    // working member out of rotation and hide our own bug. `None` means exactly
    // that, so it rests nothing.
    let Some(cause) = pool::CooldownCause::from_code(code) else {
        return;
    };
    let now = now_ms();
    let until = now.saturating_add(cause.duration_ms(0));
    let _ = state
        .store
        .set_connection_cooldown(connection_id, model, until, cause.code(), now);
    // Kept as a structured line so a console operator can see *why* a member was
    // skipped without reading the attempt ledger.
    eprintln!(
        "connection_rested connection={connection_id} model={model} cause={}",
        cause.code()
    );
}

/// Refresh the account used by this attempt, not the connection's current
/// binding: an operator may have rebound it while the request was in flight.
async fn refresh_attempt_account(
    state: &GatewayContext,
    account_id: Option<&str>,
) -> Option<String> {
    let account_id = account_id?;
    let _ = subscriptions::refresh_account(state, account_id)
        .await
        .ok()?;
    subscriptions::subscription_token(state, account_id)
        .await
        .ok()
}
