use crate::Store;
use anyhow::{anyhow, Result};
use gateway_domain::{RequestRecord, Usage};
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
                  ttfb_ms, duration_ms, input_tokens, output_tokens, total_tokens, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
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
                 ttfb_ms, duration_ms, input_tokens, output_tokens, total_tokens, created_at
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
                "SELECT model,
                        COUNT(*) AS calls,
                        SUM(CASE WHEN status = 'success' THEN 1 ELSE 0 END) AS succeeded,
                        SUM(CASE WHEN status = 'error' THEN 1 ELSE 0 END) AS failed,
                        SUM(CASE WHEN status = 'cancelled' THEN 1 ELSE 0 END) AS cancelled,
                        CAST(ROUND(AVG(duration_ms)) AS INTEGER) AS avg_ms,
                        MAX(duration_ms) AS max_ms,
                        MIN(created_at) AS first_at,
                        MAX(created_at) AS last_at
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
                })
            })
            .map_err(|_| anyhow!("request insight query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("request insight record invalid"));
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
                 ttfb_ms, duration_ms, input_tokens, output_tokens, total_tokens, created_at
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
        },
        created_at: row.get(13)?,
    })
}
