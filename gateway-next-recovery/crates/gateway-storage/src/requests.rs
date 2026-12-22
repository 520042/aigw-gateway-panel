use crate::Store;
use anyhow::{anyhow, Result};
use gateway_domain::{RequestAttempt, RequestRecord, RequestSkip, Usage};
use rusqlite::{params, Row};

/// How many request rows are kept. The console only ever reads the most recent
/// 200, so anything beyond this is dead weight that would otherwise grow the
/// database (and every backup) without bound for the life of the deployment.
pub const RETAINED_REQUESTS: usize = 2000;

impl Store {
    /// Persist only the domain's allowlisted request metadata, never messages,
    /// response text, Authorization headers, or full upstream error bodies.
    pub fn record(&self, record: &RequestRecord) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("request record transaction failed"))?;
        transaction
            .execute(
                "INSERT INTO requests
                 (id, source_id, model, key_id, status, status_code, error_code, stream,
                  ttfb_ms, duration_ms, input_tokens, output_tokens, total_tokens, created_at,
                  purpose, agent, cache_read_tokens, cache_write_tokens, prompt_includes_cache,
                  cost_usd, reasoning_tokens)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                         ?16, ?17, ?18, ?19, ?20, ?21)",
                params![
                    record.id,
                    record.source_id,
                    record.model,
                    record.key_id,
                    record.status,
                    record.status_code,
                    record.error_code,
                    record.stream,
                    record.ttfb_ms,
                    record.duration_ms,
                    record.usage.input_tokens,
                    record.usage.output_tokens,
                    record.usage.total_tokens,
                    record.created_at,
                    record.purpose,
                    record.agent,
                    record.usage.cache_read_tokens,
                    record.usage.cache_write_tokens,
                    // NULL means "the upstream reported no cache figures"; 0/1 is
                    // the convention it reported them under.
                    (record.usage.cache_read_tokens.is_some()
                        || record.usage.cache_write_tokens.is_some())
                    .then_some(record.usage.prompt_includes_cache),
                    record.cost_usd,
                    record.usage.reasoning_tokens,
                ],
            )
            .map_err(|_| anyhow!("request record save failed"))?;
        // Trim in the same transaction as the insert; nothing else ever deletes
        // from this table, so without this it would grow forever. Newest rows
        // are kept by insertion order (rowid) rather than by `created_at`, so a
        // clock that jumps backwards cannot delete fresh history.
        transaction
            .execute(
                "DELETE FROM requests WHERE rowid NOT IN (
                     SELECT rowid FROM requests ORDER BY rowid DESC LIMIT ?1
                 )",
                [RETAINED_REQUESTS as i64],
            )
            .map_err(|_| anyhow!("request history trim failed"))?;
        transaction
            .commit()
            .map_err(|_| anyhow!("request record commit failed"))?;
        Ok(())
    }

    /// Total rows currently stored, independent of the console's 200-row page.
    /// Used by tests to prove the retention bound actually holds.
    pub fn count_requests(&self) -> Result<usize> {
        self.connection()?
            .query_row("SELECT count(*) FROM requests", [], |row| {
                row.get::<_, i64>(0)
            })
            .map(|count| count as usize)
            .map_err(|_| anyhow!("request count failed"))
    }

    pub fn requests(&self) -> Result<Vec<RequestRecord>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT id, source_id, model, key_id, status, status_code, error_code, stream,
                 ttfb_ms, duration_ms, input_tokens, output_tokens, total_tokens, created_at,
                 purpose, agent, cache_read_tokens, cache_write_tokens, prompt_includes_cache,
                 cost_usd, reasoning_tokens
                 FROM requests ORDER BY created_at DESC, rowid DESC LIMIT 200",
            )
            .map_err(|_| anyhow!("request history query failed"))?;
        let result = statement
            .query_map([], read_request)
            .map_err(|_| anyhow!("request history query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("request record invalid"));
        result
    }

    /// Every retained row, newest first — what the CSV export writes.
    ///
    /// `requests()` is the console's 200-row page; the table itself keeps
    /// `RETAINED_REQUESTS` rows. An export that silently stopped at the page
    /// size would be wrong for its one purpose: auditing the whole window.
    pub fn requests_all(&self) -> Result<Vec<RequestRecord>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT id, source_id, model, key_id, status, status_code, error_code, stream,
                 ttfb_ms, duration_ms, input_tokens, output_tokens, total_tokens, created_at,
                 purpose, agent, cache_read_tokens, cache_write_tokens, prompt_includes_cache,
                 cost_usd, reasoning_tokens
                 FROM requests ORDER BY created_at DESC, rowid DESC LIMIT ?1",
            )
            .map_err(|_| anyhow!("request history query failed"))?;
        let result = statement
            .query_map([RETAINED_REQUESTS as i64], read_request)
            .map_err(|_| anyhow!("request history query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("request record invalid"));
        result
    }

    /// Persist one outbound attempt. Called while the request is in flight.
    pub fn record_attempt(&self, attempt: &RequestAttempt) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO request_attempts
                 (request_id, position, source_id, account_id, model, status,
                  status_code, error_code, duration_ms, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    attempt.request_id,
                    attempt.position,
                    attempt.source_id,
                    attempt.account_id,
                    attempt.model,
                    attempt.status,
                    attempt.status_code,
                    attempt.error_code,
                    attempt.duration_ms,
                    attempt.created_at,
                ],
            )
            .map_err(|_| anyhow!("request attempt save failed"))?;
        Ok(())
    }

    /// Attempts for one request, in the order they were made.
    ///
    /// A request from before this table existed has no rows; the console shows
    /// "not recorded" rather than inferring attempts from the current config.
    pub fn request_attempts(&self, request_id: &str) -> Result<Vec<RequestAttempt>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT request_id, position, source_id, account_id, model, status,
                        status_code, error_code, duration_ms, created_at
                 FROM request_attempts WHERE request_id = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("request attempt query failed"))?;
        let rows = statement
            .query_map([request_id], |row| {
                Ok(RequestAttempt {
                    request_id: row.get(0)?,
                    position: row.get(1)?,
                    source_id: row.get(2)?,
                    account_id: row.get(3)?,
                    model: row.get(4)?,
                    status: row.get(5)?,
                    status_code: row.get(6)?,
                    error_code: row.get(7)?,
                    duration_ms: row.get(8)?,
                    created_at: row.get(9)?,
                })
            })
            .map_err(|_| anyhow!("request attempt query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("request attempt record invalid"))?;
        Ok(rows)
    }

    /// Persist the candidates skipped before the outbound attempts.
    pub fn record_request_skips(&self, skips: &[RequestSkip]) -> Result<()> {
        if skips.is_empty() {
            return Ok(());
        }
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("request skip transaction failed"))?;
        for skip in skips {
            transaction
                .execute(
                    "INSERT INTO request_skips
                     (request_id, position, source_id, account_id, reason, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        skip.request_id,
                        skip.position,
                        skip.source_id,
                        skip.account_id,
                        skip.reason,
                        skip.created_at,
                    ],
                )
                .map_err(|_| anyhow!("request skip save failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("request skip commit failed"))?;
        Ok(())
    }

    /// Skipped candidates for one request, in pool order.
    pub fn request_skips(&self, request_id: &str) -> Result<Vec<RequestSkip>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT request_id, position, source_id, account_id, reason, created_at
                 FROM request_skips WHERE request_id = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("request skip query failed"))?;
        let rows = statement
            .query_map([request_id], |row| {
                Ok(RequestSkip {
                    request_id: row.get(0)?,
                    position: row.get(1)?,
                    source_id: row.get(2)?,
                    account_id: row.get(3)?,
                    reason: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })
            .map_err(|_| anyhow!("request skip query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("request skip record invalid"))?;
        Ok(rows)
    }

    /// Aggregate call behaviour per model over a time window.
    ///
    /// `since` and `until` are milliseconds since the epoch, half-open
    /// `[since, until)` so two adjacent windows never double-count a record.
    ///
    /// Aggregating in SQL is the whole point: the table holds
    /// `RETAINED_REQUESTS` rows while the console's history page only ever sees
    /// 200 of them. Summing in the browser would silently report a tenth of the
    /// traffic, and the fraction would change with load.
    pub fn request_insights(&self, since: u64, until: u64) -> Result<Vec<ModelInsight>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                // `avg(duration_ms)` over an all-integer column is a real value in
                // SQLite; it is rounded here rather than in the caller so both the
                // console and any future reader see one number.
                // `prompt_tokens` is the real prompt size with each row's
                // reporting convention applied: OpenAI-compatible rows already
                // count cached tokens inside `input_tokens`, Anthropic-style rows
                // do not. Dividing by anything else double-counts one family.
                "SELECT model,
                        COUNT(*) AS calls,
                        SUM(CASE WHEN status = 'success' THEN 1 ELSE 0 END) AS succeeded,
                        SUM(CASE WHEN status = 'error' THEN 1 ELSE 0 END) AS failed,
                        SUM(CASE WHEN status = 'cancelled' THEN 1 ELSE 0 END) AS cancelled,
                        CAST(ROUND(AVG(duration_ms)) AS INTEGER) AS avg_ms,
                        MAX(duration_ms) AS max_ms,
                        MIN(created_at) AS first_at,
                        MAX(created_at) AS last_at,
                        SUM(COALESCE(input_tokens, 0)) AS input_tokens,
                        SUM(COALESCE(output_tokens, 0)) AS output_tokens,
                        SUM(CASE WHEN prompt_includes_cache = 1
                                 THEN COALESCE(input_tokens, 0)
                                 ELSE COALESCE(input_tokens, 0)
                                      + COALESCE(cache_read_tokens, 0)
                                      + COALESCE(cache_write_tokens, 0) END) AS prompt_tokens,
                        SUM(COALESCE(cache_read_tokens, 0)) AS cache_read_tokens,
                        SUM(COALESCE(cache_write_tokens, 0)) AS cache_write_tokens,
                        COUNT(cache_read_tokens) AS cache_reported,
                        SUM(CASE WHEN COALESCE(output_tokens, 0) > 0
                                      AND duration_ms > COALESCE(ttfb_ms, 0)
                                 THEN output_tokens ELSE 0 END) AS timed_tokens,
                        SUM(CASE WHEN COALESCE(output_tokens, 0) > 0
                                      AND duration_ms > COALESCE(ttfb_ms, 0)
                                 THEN duration_ms - COALESCE(ttfb_ms, 0) ELSE 0 END) AS timed_ms,
                        MAX(CASE WHEN prompt_includes_cache = 1
                                 THEN COALESCE(input_tokens, 0)
                                 ELSE COALESCE(input_tokens, 0)
                                      + COALESCE(cache_read_tokens, 0)
                                      + COALESCE(cache_write_tokens, 0) END) AS largest_prompt,
                        SUM(COALESCE(cost_usd, 0)) AS cost_usd,
                        COUNT(cost_usd) AS priced_calls
                 FROM requests
                 WHERE created_at >= ?1 AND created_at < ?2
                 GROUP BY model
                 ORDER BY calls DESC, model",
            )
            .map_err(|_| anyhow!("request insight query failed"))?;
        let result = statement
            .query_map(params![since as i64, until as i64], |row| {
                Ok(ModelInsight {
                    model: row.get(0)?,
                    calls: row.get::<_, i64>(1)? as u64,
                    succeeded: row.get::<_, i64>(2)? as u64,
                    failed: row.get::<_, i64>(3)? as u64,
                    cancelled: row.get::<_, i64>(4)? as u64,
                    average_ms: row.get::<_, i64>(5)? as u64,
                    slowest_ms: row.get::<_, i64>(6)? as u64,
                    first_at: row.get(7)?,
                    last_at: row.get(8)?,
                    input_tokens: row.get(9)?,
                    output_tokens: row.get(10)?,
                    prompt_tokens: row.get(11)?,
                    cache_read_tokens: row.get(12)?,
                    cache_write_tokens: row.get(13)?,
                    cache_reported: row.get(14)?,
                    timed_tokens: row.get::<_, i64>(15)? as u64,
                    timed_ms: row.get::<_, i64>(16)? as u64,
                    largest_prompt: row.get::<_, i64>(17)? as u64,
                    cost_usd: row.get(18)?,
                    priced_calls: row.get(19)?,
                })
            })
            .map_err(|_| anyhow!("request insight query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("request insight record invalid"));
        result
    }

    /// One row per UTC calendar day in the window, newest day first.
    ///
    /// `usage:day` (the read community page plugins use) is a per-day view, and
    /// the plugin asks for a window of up to "all my history". Doing that in the
    /// browser would mean pulling every retained request row; SQLite groups it in
    /// one pass and the answer stays small no matter how busy the gateway is.
    pub fn request_days(&self, since: u64, until: u64) -> Result<Vec<RequestDay>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT strftime('%Y-%m-%d', created_at / 1000, 'unixepoch') AS day,
                        COUNT(*) AS calls,
                        SUM(CASE WHEN status = 'success' THEN 1 ELSE 0 END) AS succeeded,
                        SUM(CASE WHEN status = 'error' THEN 1 ELSE 0 END) AS failed,
                        SUM(CASE WHEN status = 'cancelled' THEN 1 ELSE 0 END) AS cancelled,
                        SUM(COALESCE(input_tokens, 0)) AS input_tokens,
                        SUM(COALESCE(output_tokens, 0)) AS output_tokens,
                        SUM(CASE WHEN prompt_includes_cache = 1
                                 THEN COALESCE(input_tokens, 0)
                                 ELSE COALESCE(input_tokens, 0)
                                      + COALESCE(cache_read_tokens, 0)
                                      + COALESCE(cache_write_tokens, 0) END) AS prompt_tokens,
                        SUM(COALESCE(cache_read_tokens, 0)) AS cache_read_tokens,
                        SUM(COALESCE(cache_write_tokens, 0)) AS cache_write_tokens,
                        -- Rows whose upstream said nothing about cache: a day that
                        -- is all of these has an unknown hit rate, not a zero one.
                        SUM(CASE WHEN cache_read_tokens IS NULL AND cache_write_tokens IS NULL
                                 THEN COALESCE(input_tokens, 0) ELSE 0 END) AS cache_unknown_tokens,
                        SUM(COALESCE(cost_usd, 0)) AS cost_usd,
                        COUNT(cost_usd) AS priced_calls
                 FROM requests
                 WHERE created_at >= ?1 AND created_at < ?2
                 GROUP BY day
                 ORDER BY day DESC",
            )
            .map_err(|_| anyhow!("request day query failed"))?;
        let result = statement
            .query_map(params![since as i64, until as i64], |row| {
                Ok(RequestDay {
                    date: row.get(0)?,
                    calls: row.get::<_, i64>(1)? as u64,
                    succeeded: row.get::<_, i64>(2)? as u64,
                    failed: row.get::<_, i64>(3)? as u64,
                    cancelled: row.get::<_, i64>(4)? as u64,
                    input_tokens: row.get(5)?,
                    output_tokens: row.get(6)?,
                    prompt_tokens: row.get(7)?,
                    cache_read_tokens: row.get(8)?,
                    cache_write_tokens: row.get(9)?,
                    cache_unknown_tokens: row.get(10)?,
                    cost_usd: row.get(11)?,
                    priced_calls: row.get(12)?,
                })
            })
            .map_err(|_| anyhow!("request day query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("request day record invalid"));
        result
    }

    /// One row per caller label (`X-Magpie-Agent`) in the window.
    ///
    /// Unnamed traffic is grouped under an empty label rather than dropped: a
    /// breakdown that silently omits most calls would not add up to the totals
    /// on the same page. Ordering is by traffic, then name, so the list is
    /// stable between refreshes.
    pub fn request_agents(&self, since: u64, until: u64) -> Result<Vec<AgentInsight>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT COALESCE(agent, '') AS agent,
                        COUNT(*) AS calls,
                        SUM(CASE WHEN status = 'success' THEN 1 ELSE 0 END) AS succeeded,
                        SUM(CASE WHEN status = 'error' THEN 1 ELSE 0 END) AS failed,
                        SUM(CASE WHEN status = 'cancelled' THEN 1 ELSE 0 END) AS cancelled,
                        SUM(COALESCE(input_tokens, 0)) AS input_tokens,
                        SUM(COALESCE(output_tokens, 0)) AS output_tokens,
                        SUM(COALESCE(cache_read_tokens, 0)) AS cache_read_tokens,
                        SUM(COALESCE(cost_usd, 0)) AS cost_usd,
                        COUNT(cost_usd) AS priced_calls,
                        MAX(created_at) AS last_at
                 FROM requests
                 WHERE created_at >= ?1 AND created_at < ?2
                 GROUP BY COALESCE(agent, '')
                 -- Named callers first on a tie: an unnamed row is a fallback,
                 -- not a peer of a label somebody chose.
                 ORDER BY calls DESC, (COALESCE(agent, '') = '') ASC, agent",
            )
            .map_err(|_| anyhow!("request agent query failed"))?;
        let result = statement
            .query_map(params![since as i64, until as i64], |row| {
                Ok(AgentInsight {
                    agent: row.get(0)?,
                    calls: row.get::<_, i64>(1)? as u64,
                    succeeded: row.get::<_, i64>(2)? as u64,
                    failed: row.get::<_, i64>(3)? as u64,
                    cancelled: row.get::<_, i64>(4)? as u64,
                    input_tokens: row.get(5)?,
                    output_tokens: row.get(6)?,
                    cache_read_tokens: row.get(7)?,
                    cost_usd: row.get(8)?,
                    priced_calls: row.get(9)?,
                    last_at: row.get(10)?,
                })
            })
            .map_err(|_| anyhow!("request agent query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("request agent record invalid"));
        result
    }

    /// Total rows in the window, and the oldest row the table still holds.
    ///
    /// The second value is what lets the console say "this window is only
    /// covered from X" instead of presenting a trimmed aggregate as complete.
    pub fn request_coverage(&self, since: u64, until: u64) -> Result<WindowCoverage> {
        let connection = self.connection()?;
        let in_window = connection
            .query_row(
                "SELECT COUNT(*) FROM requests WHERE created_at >= ?1 AND created_at < ?2",
                params![since as i64, until as i64],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|_| anyhow!("request coverage query failed"))? as u64;
        // `MIN(created_at)` over the whole table, not the window: the question is
        // whether rows *before* this window were already trimmed away.
        let oldest: Option<u64> = connection
            .query_row("SELECT MIN(created_at) FROM requests", [], |row| {
                row.get::<_, Option<i64>>(0)
            })
            .map_err(|_| anyhow!("request coverage query failed"))?
            .map(|value| value.max(0) as u64);
        // Whether retention has actually dropped anything yet. Below the cap the
        // table holds every row ever written, so a gap at the start of a window
        // means "no traffic then", not "trimmed away".
        let retained_total = connection
            .query_row("SELECT COUNT(*) FROM requests", [], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(|_| anyhow!("request coverage query failed"))?
            as u64;
        Ok(WindowCoverage {
            in_window,
            oldest_retained: oldest,
            retained_total,
        })
    }

    /// Successful calls in the window that did **not** go to a demo source.
    ///
    /// The onboarding step "make a real call" means exactly that: exercising the
    /// built-in mock proves the gateway starts, not that an upstream works. The
    /// join is on the source table, which is the only place that knows a source is
    /// a demo, and it is a LEFT JOIN so a deleted source's rows still count as
    /// real (the row outlives the source by design).
    pub fn real_successes(&self, since: u64, until: u64) -> Result<u64> {
        let connection = self.connection()?;
        let count = connection
            .query_row(
                "SELECT COUNT(*) FROM requests r
                 LEFT JOIN sources s ON s.id = r.source_id
                 WHERE r.created_at >= ?1 AND r.created_at < ?2
                   AND r.status = 'success'
                   AND (s.is_demo IS NULL OR s.is_demo = 0)",
                params![since as i64, until as i64],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|_| anyhow!("real success query failed"))?;
        Ok(count.max(0) as u64)
    }

    /// The most recent `limit` records inside a window, for the pipeline strip.
    pub fn request_window(
        &self,
        since: u64,
        until: u64,
        limit: usize,
    ) -> Result<Vec<RequestRecord>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT id, source_id, model, key_id, status, status_code, error_code, stream,
                 ttfb_ms, duration_ms, input_tokens, output_tokens, total_tokens, created_at,
                 purpose, agent, cache_read_tokens, cache_write_tokens, prompt_includes_cache,
                 cost_usd, reasoning_tokens
                 FROM requests WHERE created_at >= ?1 AND created_at < ?2
                 ORDER BY created_at DESC, rowid DESC LIMIT ?3",
            )
            .map_err(|_| anyhow!("request window query failed"))?;
        let result = statement
            .query_map(
                params![since as i64, until as i64, limit as i64],
                read_request,
            )
            .map_err(|_| anyhow!("request window query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("request window record invalid"));
        result
    }
}


/// One member's exponentially-decayed recent usage, for the `usage` strategy.
///
/// `weight` is a decayed sum of tokens served: a request `age` ms old counts
/// as `tokens * 0.5^(age / half_life)`, so an account used heavily an hour ago
/// weighs less than one used lightly a moment ago. Not an allowance reading:
/// the store has no vendor windows; this is what *this gateway* sent through
/// the member lately.
#[derive(Debug, Clone)]
pub struct UsageWeight {
    pub source_id: String,
    pub model: String,
    pub weight: f64,
}

/// One member's exponentially-decayed recent speed, for the `fast` strategy.
///
/// Both averages weight each streamed success by `strength` (the same decay
/// as [`UsageWeight`], so a fresh answer outweighs an old one); `ttft_ms` is
/// `None` when the rows carried no first-token time, `decode_tps` is `None`
/// when no row had both an output count and a positive decode time
/// (`duration_ms - ttfb_ms`). A row with neither number still contributes to
/// the decay of the others by raising the total weight — it is a real call,
/// just one that did not measure anything.
#[derive(Debug, Clone)]
pub struct SpeedSample {
    pub source_id: String,
    pub model: String,
    /// Weighted mean of `ttfb_ms`, milliseconds.
    pub ttft_ms: Option<f64>,
    /// Weighted mean decode speed, output tokens per second.
    pub decode_tps: Option<f64>,
    pub samples: u64,
}

impl Store {
    /// Decayed token totals per `(source_id, model)` over the last `window_ms`.
    ///
    /// Tokens counted are `input + output + cache_read` where each is present;
    /// a row with none of them contributes nothing rather than a guessed 0.
    /// `half_life_ms == 0` falls back to plain (un-decayed) sums.
    pub fn usage_weights(
        &self,
        now: u64,
        window_ms: u64,
        half_life_ms: u64,
    ) -> Result<Vec<UsageWeight>> {
        let since = now.saturating_sub(window_ms);
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, model, created_at,
                        COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0) + COALESCE(cache_read_tokens, 0)
                 FROM requests
                 WHERE created_at >= ?1 AND created_at <= ?2
                   AND (input_tokens IS NOT NULL OR output_tokens IS NOT NULL)",
            )
            .map_err(|_| anyhow!("usage weight query failed"))?;
        let rows = statement
            .query_map(params![since as i64, now as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? as u64,
                    row.get::<_, i64>(3)? as u64,
                ))
            })
            .map_err(|_| anyhow!("usage weight query failed"))?;
        let mut totals: std::collections::HashMap<(String, String), f64> = std::collections::HashMap::new();
        for row in rows {
            let (source_id, model, at, tokens) = row.map_err(|_| anyhow!("usage weight row invalid"))?;
            if tokens == 0 {
                continue;
            }
            let weight = tokens as f64 * decay(now.saturating_sub(at), half_life_ms);
            *totals.entry((source_id, model)).or_insert(0.0) += weight;
        }
        Ok(totals
            .into_iter()
            .map(|((source_id, model), weight)| UsageWeight { source_id, model, weight })
            .collect())
    }

    /// Decayed TTFT and decode-speed readings per `(source_id, model)`.
    ///
    /// Only rows that were streamed and measured: a non-streamed answer has no
    /// first-token time, and a failed row is a failure, not a speed. A
    /// non-streamed success is *not* evidence the member is slow — it is simply
    /// not a speed sample.
    pub fn speed_samples(
        &self,
        now: u64,
        window_ms: u64,
        half_life_ms: u64,
    ) -> Result<Vec<SpeedSample>> {
        let since = now.saturating_sub(window_ms);
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, model, created_at, ttfb_ms, duration_ms, output_tokens
                 FROM requests
                 WHERE created_at >= ?1 AND created_at <= ?2
                   AND stream = 1 AND status = 'success'",
            )
            .map_err(|_| anyhow!("speed sample query failed"))?;
        let rows = statement
            .query_map(params![since as i64, now as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? as u64,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, i64>(4)? as u64,
                    row.get::<_, Option<i64>>(5)?,
                ))
            })
            .map_err(|_| anyhow!("speed sample query failed"))?;
        struct Acc {
            weight: f64,
            ttft_sum: f64,
            ttft_weight: f64,
            tps_sum: f64,
            tps_weight: f64,
            samples: u64,
        }
        let mut acc: std::collections::HashMap<(String, String), Acc> = std::collections::HashMap::new();
        for row in rows {
            let (source_id, model, at, ttfb, duration_ms, output_tokens) =
                row.map_err(|_| anyhow!("speed sample row invalid"))?;
            let weight = decay(now.saturating_sub(at), half_life_ms).max(1e-12);
            let entry = acc.entry((source_id, model)).or_insert(Acc {
                weight: 0.0,
                ttft_sum: 0.0,
                ttft_weight: 0.0,
                tps_sum: 0.0,
                tps_weight: 0.0,
                samples: 0,
            });
            entry.weight += weight;
            entry.samples += 1;
            if let Some(ttfb) = ttfb {
                // ttfb_ms is the wait to first token; the whole duration is the cap.
                entry.ttft_sum += ttfb as f64 * weight;
                entry.ttft_weight += weight;
            }
            if let Some(tokens) = output_tokens.filter(|tokens| *tokens > 0) {
                // Decode time excludes the first-token wait when it is known;
                // without it the whole duration is the only honest denominator.
                let decode_ms = duration_ms.saturating_sub(ttfb.map_or(0, |v| v.max(0) as u64));
                if decode_ms > 0 {
                    entry.tps_sum += (tokens as f64) / (decode_ms as f64 / 1000.0) * weight;
                    entry.tps_weight += weight;
                }
            }
        }
        Ok(acc
            .into_iter()
            .map(|((source_id, model), entry)| SpeedSample {
                source_id,
                model,
                ttft_ms: (entry.ttft_weight > 0.0).then(|| entry.ttft_sum / entry.ttft_weight),
                decode_tps: (entry.tps_weight > 0.0).then(|| entry.tps_sum / entry.tps_weight),
                samples: entry.samples,
            })
            .collect())
    }
}

/// Exponential decay over `half_life_ms`; `0` means no decay.
fn decay(age_ms: u64, half_life_ms: u64) -> f64 {
    if half_life_ms == 0 {
        return 1.0;
    }
    0.5_f64.powf(age_ms as f64 / half_life_ms as f64)
}


/// One UTC calendar day of traffic, as `request_days` groups it.
#[derive(Debug, Clone)]
pub struct RequestDay {
    pub date: String,
    pub calls: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// The real prompt size, with the two cache reporting conventions reconciled.
    pub prompt_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Prompt tokens from rows whose upstream never mentioned cache at all.
    pub cache_unknown_tokens: u64,
    pub cost_usd: f64,
    pub priced_calls: u64,
}

/// One model's aggregated behaviour inside a window.
#[derive(Debug, Clone)]
pub struct ModelInsight {
    pub model: String,
    pub calls: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub average_ms: u64,
    pub slowest_ms: u64,
    pub first_at: u64,
    pub last_at: u64,
    /// `input_tokens` exactly as the upstreams reported it (already summed).
    pub input_tokens: u64,
    /// `output_tokens` exactly as the upstreams reported it (already summed).
    pub output_tokens: u64,
    /// The real prompt size, with the two reporting conventions reconciled.
    pub prompt_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Rows that reported a cache-read count. Zero means "nobody said", which is
    /// not the same as "nobody hit".
    pub cache_reported: u64,
    /// Output tokens on rows that carried both a count and a positive decode
    /// time (`duration_ms - ttfb_ms`), and that decode time summed in ms.
    /// Kept apart from `output_tokens` so a streamed reply whose `ttfb_ms` is
    /// missing cannot inflate the rate with time it never measured.
    pub timed_tokens: u64,
    pub timed_ms: u64,
    /// The largest single prompt in the group, with the same per-row
    /// convention reconciliation as `prompt_tokens`: this is what tells the
    /// operator how close a call came to the model's context window.
    pub largest_prompt: u64,
    /// Money summed over the rows that had a price, in US$.
    pub cost_usd: f64,
    /// How many rows had a price at all. Below `calls`, the sum is a floor.
    pub priced_calls: u64,
}

/// One caller label's traffic inside a window.
#[derive(Debug, Clone)]
pub struct AgentInsight {
    /// Empty when the caller sent no `X-Magpie-Agent`.
    pub agent: String,
    pub calls: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    /// Money over this caller's priced calls.
    pub cost_usd: f64,
    pub priced_calls: u64,
    pub last_at: u64,
}

/// How much of a window the retained rows actually cover.
#[derive(Debug, Clone, Copy)]
pub struct WindowCoverage {
    pub in_window: u64,
    /// Oldest `created_at` still in the table, or `None` if it is empty.
    pub oldest_retained: Option<u64>,
    /// Rows in the whole table. Compared against `RETAINED_REQUESTS` to tell
    /// "this window genuinely had no traffic" apart from "this window was
    /// trimmed".
    pub retained_total: u64,
}

fn read_request(row: &Row<'_>) -> rusqlite::Result<RequestRecord> {
    Ok(RequestRecord {
        id: row.get(0)?,
        source_id: row.get(1)?,
        model: row.get(2)?,
        key_id: row.get(3)?,
        status: row.get(4)?,
        status_code: row.get(5)?,
        error_code: row.get(6)?,
        stream: row.get(7)?,
        ttfb_ms: row.get(8)?,
        duration_ms: row.get(9)?,
        usage: Usage {
            input_tokens: row.get(10)?,
            output_tokens: row.get(11)?,
            total_tokens: row.get(12)?,
            cache_read_tokens: row.get(16)?,
            cache_write_tokens: row.get(17)?,
            // NULL (nothing reported) and 0 (reported, exclusive) are different
            // conventions; only a real report sets the flag.
            prompt_includes_cache: row.get::<_, Option<bool>>(18)?.unwrap_or(false),
            // Column 20, appended by migration 046 after `cost_usd` so every
            // existing index stays put. NULL means the upstream never split it.
            reasoning_tokens: row.get(20)?,
        },
        created_at: row.get(13)?,
        purpose: row.get(14)?,
        agent: row.get(15)?,
        cost_usd: row.get(19)?,
    })
}
