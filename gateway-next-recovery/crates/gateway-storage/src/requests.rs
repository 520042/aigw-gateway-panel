use crate::Store;
use anyhow::{anyhow, Result};
use gateway_domain::{RequestRecord, Usage};
use rusqlite::{params, Row};

impl Store {
    /// Persist only the domain's allowlisted request metadata, never messages,
    /// response text, Authorization headers, or full upstream error bodies.
    pub fn record(&self, record: &RequestRecord) -> Result<()> {
        self.connection()?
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
        Ok(())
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
