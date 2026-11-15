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
