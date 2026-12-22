//! Read-only aggregates for the console's overview page.
//!
//! The overview used to render the same `ActivityTable` as the history page,
//! which meant a page whose job is "what is happening" was actually a second
//! copy of "what happened, one row at a time". These endpoints exist so the
//! overview can answer its own question: per model, how much traffic, how slow,
//! and how busy right now.
//!
//! Two deliberate properties:
//!
//! * Aggregation happens in SQL. The table retains `RETAINED_REQUESTS` rows while
//!   the history page shows 200; summing in the browser would report a fraction
//!   of the truth that changes with load.
//! * Every response states how much of its window is actually covered. Retention
//!   trims old rows, so a 7-day window on a busy gateway may only be covered from
//!   yesterday. Saying so is the difference between a useful number and a
//!   misleading one.
use crate::{ApiError, GatewayContext};
// Imported rather than hardcoded: the two must not drift into disagreeing about
// what "the table is full" means.
use axum::{extract::Query, extract::State, Json};
use gateway_storage::requests::RETAINED_REQUESTS;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Longest window the API accepts. Asking for longer than retention can cover
/// would produce a number that looks like history but is only the tail of it.
const MAX_WINDOW_SECONDS: u64 = 7 * 24 * 60 * 60;

const DEFAULT_WINDOW: &str = "24h";
const DEFAULT_CALLS: usize = 40;
const MAX_CALLS: usize = 200;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// Parse `1h` / `24h` / `7d` (or a plain number of seconds) into seconds.
fn parse_window(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (digits, factor) = if let Some(value) = raw.strip_suffix('h') {
        (value, 60 * 60)
    } else if let Some(value) = raw.strip_suffix('d') {
        (value, 24 * 60 * 60)
    } else if let Some(value) = raw.strip_suffix('m') {
        (value, 60)
    } else if let Some(value) = raw.strip_suffix('s') {
        (value, 1)
    } else {
        (raw, 1)
    };
    // `digits` must be all ASCII digits: `parse::<u64>` alone would accept a
    // leading `+`, and a window is not a place for cleverness.
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value: u64 = digits.parse().ok()?;
    let seconds = value.checked_mul(factor)?;
    if seconds == 0 || seconds > MAX_WINDOW_SECONDS {
        return None;
    }
    Some(seconds)
}

#[derive(Debug, Deserialize)]
pub struct InsightsQuery {
    window: Option<String>,
    calls: Option<usize>,
    /// Report only, so a caller can pin a window for a test or a screenshot.
    /// Absent means "now".
    until: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct InsightsResponse {
    /// The window that was actually used, echoed back so a caller does not have
    /// to re-derive it from its own request.
    pub window: WindowEcho,
    pub coverage: Coverage,
    pub models: Vec<ModelLoad>,
    /// Traffic per caller label, busiest first. Includes an unnamed row when a
    /// caller did not send `X-Magpie-Agent`, so the breakdown adds up to the
    /// totals beside it.
    pub agents: Vec<AgentLoad>,
    /// Most recent calls in the window, newest first. Deliberately small: this
    /// feeds a strip of bars, not a table.
    pub calls: Vec<CallSummary>,
    /// Totals across the window, so the page can show a headline without adding
    /// up the per-model rows in the browser.
    pub totals: Totals,
    /// Successful calls that went to a real source, not the built-in demo. The
    /// onboarding step uses this: a demo call proves the gateway starts, not that
    /// an upstream works.
    pub real_successes: u64,
}

#[derive(Debug, Serialize)]
pub struct WindowEcho {
    pub seconds: u64,
    pub since: u64,
    pub until: u64,
}

#[derive(Debug, Serialize)]
pub struct Coverage {
    /// True when every record in the window is still in the table.
    pub complete: bool,
    /// Oldest record still retained (`null` when the table is empty). A window
    /// starting before this was trimmed, so counts inside it are a lower bound.
    pub oldest_retained: Option<u64>,
    /// Records contributing to this window.
    pub rows: u64,
}

#[derive(Debug, Serialize)]
pub struct ModelLoad {
    pub model: String,
    pub calls: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub average_ms: u64,
    pub slowest_ms: u64,
    pub first_at: u64,
    pub last_at: u64,
    /// Running right now.
    pub in_flight: u64,
    /// Highest concurrency this process has seen for this model. Not a capacity:
    /// the gateway imposes no per-model limit, so there is no honest denominator.
    pub peak_in_flight: u64,
    /// Prompt size with the two reporting conventions reconciled (see `Usage`).
    pub prompt_tokens: u64,
    /// Prompt tokens the upstream served from its cache.
    pub cache_read_tokens: u64,
    /// Prompt tokens the upstream wrote into its cache (Anthropic families only).
    pub cache_write_tokens: u64,
    /// `cache_read / prompt`, or `null` when no source reported a cache count —
    /// "nobody said" must not be rendered as "0% hit".
    pub cache_hit_rate: Option<f64>,
    /// Money summed over the calls that had a price, in US$.
    pub cost_usd: f64,
    /// Calls that had a price. Below `calls`, the sum is a floor, and the console
    /// says so instead of presenting it as the whole bill.
    pub priced_calls: u64,
    /// Decode speed over the rows that measured it: output tokens per second of
    /// `duration_ms - ttfb_ms`. `None` when nothing carried a positive decode
    /// time — a rate over zero milliseconds is not "0 tok/s".
    pub output_tps: Option<f64>,
    /// The largest single prompt in the window, reconciled across reporting
    /// conventions (see `Usage`).
    pub largest_prompt: u64,
    /// The widest context window any connection advertises for this model, or
    /// `None` when no connection reports one. The same model on several
    /// connections may differ; the widest is used, so the ratio below is a
    /// lower bound on how full a call was.
    pub context_window: Option<u64>,
    /// `largest_prompt / context_window` as a percentage, one decimal. `None`
    /// when the window is unknown — a 0% would claim the prompt was empty.
    pub context_used_pct: Option<f64>,
}

/// One caller label's traffic in the window.
#[derive(Debug, Serialize)]
pub struct AgentLoad {
    /// The `X-Magpie-Agent` value, or `null` for calls that named none.
    pub agent: Option<String>,
    pub calls: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    /// Money over this caller's priced calls, in US$.
    pub cost_usd: f64,
    pub priced_calls: u64,
    pub last_at: u64,
}

#[derive(Debug, Serialize)]
pub struct CallSummary {
    pub model: String,
    pub source_id: String,
    pub status: String,
    pub status_code: u16,
    pub duration_ms: u64,
    pub ttfb_ms: Option<u64>,
    pub created_at: u64,
}

#[derive(Debug, Serialize)]
pub struct Totals {
    pub calls: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    /// Sum of the per-model reconciled prompt sizes.
    pub prompt_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Whole-window hit rate; `null` when no source reported a cache count.
    pub cache_hit_rate: Option<f64>,
    pub cost_usd: f64,
    pub priced_calls: u64,
    /// Whole-window decode speed, same rule as `ModelLoad.output_tps`: the
    /// token sum over the millisecond sum, not an average of per-call rates.
    pub output_tps: Option<f64>,
}

/// Rounded to four decimals so the JSON stays readable; a rate is a ratio, not a
/// measurement with more precision than the token counts carry.
fn ratio(read: u64, prompt: u64) -> f64 {
    if prompt == 0 {
        return 0.0;
    }
    ((read as f64 / prompt as f64) * 10_000.0).round() / 10_000.0
}

fn hit_rate(reported: u64, read: u64, prompt: u64) -> Option<f64> {
    (reported > 0).then(|| ratio(read, prompt))
}

/// Six decimals: below a micro-dollar the number is louder than the token counts
/// it came from.
fn round_money(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// Decode speed: tokens per second of the time actually spent decoding
/// (`duration_ms - ttfb_ms`). One decimal — the inputs are whole tokens and
/// whole milliseconds. `None` when no millisecond was recorded: a rate over
/// zero time is not "0 tok/s".
fn tokens_per_second(tokens: u64, ms: u64) -> Option<f64> {
    (ms > 0).then(|| ((tokens as f64) * 1000.0 / ms as f64 * 10.0).round() / 10.0)
}

/// How full the context window got, as a percentage with one decimal. `None`
/// when the window is unknown or zero — "0%" would claim an empty prompt.
fn context_used_pct(tokens: u64, window: Option<u64>) -> Option<f64> {
    window
        .filter(|value| *value > 0)
        .map(|value| ((tokens as f64) * 1000.0 / value as f64).round() / 10.0)
}

pub async fn insights(
    State(state): State<GatewayContext>,
    Query(query): Query<InsightsQuery>,
) -> Result<Json<InsightsResponse>, ApiError> {
    let seconds = match query.window.as_deref() {
        None => parse_window(DEFAULT_WINDOW).expect("default window must parse"),
        Some(raw) => parse_window(raw).ok_or_else(|| ApiError::new(400, "INVALID_WINDOW"))?,
    };
    let calls = query.calls.unwrap_or(DEFAULT_CALLS);
    if calls == 0 || calls > MAX_CALLS {
        return Err(ApiError::new(400, "INVALID_CALLS"));
    }
    // `until` defaults to now. A caller-supplied value is clamped to now: a
    // window in the future would be empty and look like an outage.
    let now = now_ms();
    let until = query.until.map(|value| value.min(now)).unwrap_or(now);
    let since = until.saturating_sub(seconds.saturating_mul(1000));

    let rows = state
        .store
        .request_insights(since, until)
        .map_err(ApiError::storage)?;
    let agents = state
        .store
        .request_agents(since, until)
        .map_err(ApiError::storage)?
        .into_iter()
        .map(|row| AgentLoad {
            agent: (!row.agent.is_empty()).then_some(row.agent),
            calls: row.calls,
            succeeded: row.succeeded,
            failed: row.failed,
            cancelled: row.cancelled,
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            cache_read_tokens: row.cache_read_tokens,
            cost_usd: round_money(row.cost_usd),
            priced_calls: row.priced_calls,
            last_at: row.last_at,
        })
        .collect();
    let coverage = state
        .store
        .request_coverage(since, until)
        .map_err(ApiError::storage)?;
    let window_records = state
        .store
        .request_window(since, until, calls)
        .map_err(ApiError::storage)?;

    // Live load comes from the process, not the table: a running request has not
    // been written yet, and that is exactly the one the operator wants to see.
    let live = state.metrics.model_loads();
    let context_windows = state
        .store
        .model_context_windows()
        .map_err(ApiError::storage)?;
    let timed_tokens: u64 = rows.iter().map(|row| row.timed_tokens).sum();
    let timed_ms: u64 = rows.iter().map(|row| row.timed_ms).sum();
    let mut models: Vec<ModelLoad> = rows
        .into_iter()
        .map(|row| {
            let (in_flight, peak_in_flight) = live
                .iter()
                .find(|(model, _, _)| model == &row.model)
                .map(|(_, in_flight, peak)| (*in_flight, *peak))
                .unwrap_or((0, 0));
            let context_window = context_windows.get(&row.model).copied();
            ModelLoad {
                model: row.model,
                calls: row.calls,
                succeeded: row.succeeded,
                failed: row.failed,
                cancelled: row.cancelled,
                average_ms: row.average_ms,
                slowest_ms: row.slowest_ms,
                first_at: row.first_at,
                last_at: row.last_at,
                in_flight,
                peak_in_flight,
                prompt_tokens: row.prompt_tokens,
                cache_read_tokens: row.cache_read_tokens,
                cache_write_tokens: row.cache_write_tokens,
                cache_hit_rate: hit_rate(
                    row.cache_reported,
                    row.cache_read_tokens,
                    row.prompt_tokens,
                ),
                cost_usd: round_money(row.cost_usd),
                priced_calls: row.priced_calls,
                output_tps: tokens_per_second(row.timed_tokens, row.timed_ms),
                largest_prompt: row.largest_prompt,
                context_window,
                context_used_pct: context_used_pct(row.largest_prompt, context_window),
            }
        })
        .collect();
    // A model with a request running but no finished record in this window (a
    // long stream, or the first call after a restart) would otherwise be missing
    // from the list even though it is the busiest thing on the gateway.
    for (model, in_flight, peak) in &live {
        if *in_flight == 0 || models.iter().any(|entry| &entry.model == model) {
            continue;
        }
        models.push(ModelLoad {
            model: model.clone(),
            calls: 0,
            succeeded: 0,
            failed: 0,
            cancelled: 0,
            average_ms: 0,
            slowest_ms: 0,
            first_at: 0,
            last_at: 0,
            in_flight: *in_flight,
            peak_in_flight: *peak,
            prompt_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            cache_hit_rate: None,
            cost_usd: 0.0,
            priced_calls: 0,
            output_tps: None,
            largest_prompt: 0,
            context_window: context_windows.get(model).copied(),
            context_used_pct: None,
        });
    }
    // Running models first, then by traffic. The page is about the present.
    models.sort_by(|a, b| {
        b.in_flight
            .cmp(&a.in_flight)
            .then(b.calls.cmp(&a.calls))
            .then(a.model.cmp(&b.model))
    });

    let real_successes = state
        .store
        .real_successes(since, until)
        .map_err(ApiError::storage)?;
    let prompt_tokens: u64 = models.iter().map(|model| model.prompt_tokens).sum();
    let cache_read_tokens: u64 = models.iter().map(|model| model.cache_read_tokens).sum();
    // A model only contributes to "was it reported" when it had traffic; live-only
    // entries carry zeros and no report.
    let cache_was_reported = models
        .iter()
        .any(|model| model.calls > 0 && model.cache_hit_rate.is_some());
    let totals = Totals {
        calls: models.iter().map(|model| model.calls).sum(),
        succeeded: models.iter().map(|model| model.succeeded).sum(),
        failed: models.iter().map(|model| model.failed).sum(),
        cancelled: models.iter().map(|model| model.cancelled).sum(),
        prompt_tokens,
        cache_read_tokens,
        cache_write_tokens: models.iter().map(|model| model.cache_write_tokens).sum(),
        cache_hit_rate: cache_was_reported.then(|| ratio(cache_read_tokens, prompt_tokens)),
        cost_usd: round_money(models.iter().map(|model| model.cost_usd).sum()),
        priced_calls: models.iter().map(|model| model.priced_calls).sum(),
        output_tps: tokens_per_second(timed_tokens, timed_ms),
    };
    let calls = window_records
        .into_iter()
        .map(|record| CallSummary {
            model: record.model,
            source_id: record.source_id,
            status: record.status,
            status_code: record.status_code,
            duration_ms: record.duration_ms,
            ttfb_ms: record.ttfb_ms,
            created_at: record.created_at,
        })
        .collect();

    Ok(Json(InsightsResponse {
        window: WindowEcho {
            seconds,
            since,
            until,
        },
        coverage: Coverage {
            // "Complete" answers one question only: were records that belong to
            // this window deleted by retention?
            //
            // The subtle case is a window whose start is earlier than the oldest
            // surviving row. That can mean either "the beginning was trimmed" or
            // "there was simply no traffic then", and the two must not be
            // conflated: reporting an idle gateway as truncated is as misleading
            // as reporting a trimmed window as complete.
            //
            // `retained_total` separates them. Below the retention cap nothing
            // has ever been dropped, so any gap in the window is real quiet.
            // At the cap, trimming has happened, and `oldest_retained > since`
            // means the start of this window is gone.
            complete: match coverage.oldest_retained {
                None => true,
                Some(oldest) => {
                    coverage.retained_total < RETAINED_REQUESTS as u64 || oldest <= since
                }
            },
            oldest_retained: coverage.oldest_retained,
            rows: coverage.in_window,
        },
        models,
        agents,
        calls,
        totals,
        real_successes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_accept_the_documented_forms_only() {
        assert_eq!(parse_window("1h"), Some(3600));
        assert_eq!(parse_window("24h"), Some(86400));
        assert_eq!(parse_window("7d"), Some(7 * 86400));
        assert_eq!(parse_window("90m"), Some(5400));
        assert_eq!(parse_window("45s"), Some(45));
        assert_eq!(parse_window("120"), Some(120));
        // Reasonable-looking but wrong input must be refused, not reinterpreted.
        for bad in [
            "", "h", "0h", "8d", "-1h", "+1h", "1.5h", "1H", "1 h", "abc",
        ] {
            assert_eq!(parse_window(bad), None, "{bad:?} should be refused");
        }
    }

    #[test]
    fn a_window_longer_than_retention_can_cover_is_refused() {
        // 8 days is past the documented maximum; accepting it would return a
        // number that looks like a week of history but is only its tail.
        assert_eq!(parse_window("8d"), None);
        assert_eq!(parse_window("7d"), Some(MAX_WINDOW_SECONDS));
    }
}
