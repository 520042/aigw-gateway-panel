use crate::{
    sources::{read_source, SOURCE_COLUMNS},
    Store,
};
use anyhow::{anyhow, ensure, Result};
use gateway_domain::{
    now_ms, ModelCheck, ProbeSource, SourceRecord, VerificationBatch, VerificationJob,
    VerificationSettings, VerificationState,
};
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use std::collections::HashSet;

const DAILY_LIMIT: usize = 40;
const QUEUE_LIMIT: usize = 100;
/// How long a `running` job may hold its worker slot before another worker may
/// reclaim it. Generous compared with the 30s probe timeout + retries, so a
/// slow-but-alive job is never stolen, while a dead one frees the slot.
const VERIFICATION_LEASE_MS: u64 = 180_000;
const JOB_COLUMNS: &str = "id, batch_id, source_id, model, revision, automatic, status, created_at, request_id, error_code";
const DAY_MS: u64 = 86_400_000;
pub(crate) fn db_error(_: impl std::fmt::Debug) -> anyhow::Error {
    anyhow!("VERIFY_STORAGE")
}
fn identifier() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn read_probe(connection: &Connection, id: &str) -> Result<Option<ProbeSource>> {
    connection.query_row(
        &format!("SELECT {SOURCE_COLUMNS}, encrypted_secret, config_revision FROM sources WHERE id = ?1"),
        [id], |row| Ok(ProbeSource {
            record: SourceRecord { source: read_source(row)?, encrypted_secret: row.get(crate::sources::ENCRYPTED_SECRET_INDEX)? },
            revision: row.get(crate::sources::CONFIG_REVISION_INDEX)?,
        }),
    ).optional().map_err(db_error)
}
pub(crate) fn read_settings(connection: &Connection, id: &str) -> Result<VerificationSettings> {
    let row: Option<(bool, String)> = connection
        .query_row(
            "SELECT enabled, models FROM verification_settings WHERE source_id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(db_error)?;
    let Some((enabled, models)) = row else {
        return Ok(VerificationSettings::default());
    };
    Ok(VerificationSettings {
        enabled,
        models: serde_json::from_str(&models).map_err(db_error)?,
    })
}
fn validate_models(models: &[String], available: &[String]) -> Result<()> {
    ensure!(models.len() <= 20, "VERIFY_LIMIT");
    let unique: HashSet<_> = models.iter().collect();
    ensure!(
        unique.len() == models.len() && models.iter().all(|m| available.contains(m)),
        "VERIFY_MODELS"
    );
    Ok(())
}
fn read_job(row: &Row<'_>) -> rusqlite::Result<VerificationJob> {
    Ok(VerificationJob {
        id: row.get(0)?,
        batch_id: row.get(1)?,
        source_id: row.get(2)?,
        model: row.get(3)?,
        revision: row.get(4)?,
        automatic: row.get(5)?,
        status: row.get(6)?,
        created_at: row.get(7)?,
        request_id: row.get(8)?,
        error_code: row.get(9)?,
    })
}
fn permitted(connection: &Connection, job: &VerificationJob) -> Result<bool> {
    let Some(probe) = read_probe(connection, &job.source_id)? else {
        return Ok(false);
    };
    let source = &probe.record.source;
    if probe.revision != job.revision || !source.enabled || !source.models.contains(&job.model) {
        return Ok(false);
    }
    if job.automatic {
        let settings = read_settings(connection, &job.source_id)?;
        return Ok(!source.is_demo && settings.enabled && settings.models.contains(&job.model));
    }
    Ok(true)
}
fn current(connection: &Connection, job: &VerificationJob) -> Result<bool> {
    let stored = connection
        .query_row(
            &format!("SELECT {JOB_COLUMNS} FROM verification_jobs WHERE id = ?1"),
            [&job.id],
            read_job,
        )
        .optional()
        .map_err(db_error)?;
    let Some(stored) = stored else {
        return Ok(false);
    };
    if stored.status != "running"
        || stored.source_id != job.source_id
        || stored.model != job.model
        || stored.revision != job.revision
        || stored.batch_id != job.batch_id
        || stored.automatic != job.automatic
    {
        return Ok(false);
    }
    permitted(connection, &stored)
}
fn attempts_today(connection: &Connection, id: &str) -> Result<usize> {
    Ok(connection
        .query_row(
            "SELECT attempts FROM verification_daily_admissions WHERE source_id = ?1 AND day = ?2",
            params![id, now_ms() / DAY_MS],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_error)?
        .unwrap_or(0))
}
fn read_batches(connection: &Connection, id: &str) -> Result<Vec<VerificationBatch>> {
    let mut statement = connection.prepare(
        "SELECT id, trigger, created_at FROM verification_batches WHERE source_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 10"
    ).map_err(db_error)?;
    let headers = statement
        .query_map([id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u64>(2)?,
            ))
        })
        .map_err(db_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error)?;
    headers
        .into_iter()
        .map(|(batch_id, trigger, created_at)| {
            read_batch(connection, id, &batch_id, trigger, created_at)
        })
        .collect()
}
fn read_batch(
    connection: &Connection,
    source_id: &str,
    id: &str,
    trigger: String,
    created_at: u64,
) -> Result<VerificationBatch> {
    let mut statement = connection
        .prepare(&format!(
            "SELECT {JOB_COLUMNS} FROM verification_jobs WHERE batch_id = ?1 ORDER BY rowid"
        ))
        .map_err(db_error)?;
    let jobs = statement
        .query_map([id], read_job)
        .map_err(db_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error)?;
    let queued = jobs.iter().filter(|j| j.status == "queued").count();
    let running = jobs.iter().filter(|j| j.status == "running").count();
    let cancelled = jobs
        .iter()
        .filter(|j| matches!(j.status.as_str(), "cancelled" | "interrupted"))
        .count();
    let completed = jobs.len() - queued - running - cancelled;
    let status = if running > 0 {
        "running"
    } else if queued > 0 {
        "queued"
    } else if jobs.iter().all(|j| j.status == "interrupted") {
        "interrupted"
    } else if completed == 0 && cancelled > 0 {
        "cancelled"
    } else {
        "completed"
    };
    Ok(VerificationBatch {
        id: id.into(),
        source_id: source_id.into(),
        trigger,
        status: status.into(),
        total: jobs.len(),
        queued,
        running,
        completed,
        cancelled,
        created_at,
        jobs,
    })
}

pub(crate) fn validate_settings(
    settings: &VerificationSettings,
    source: &gateway_domain::Source,
) -> Result<()> {
    validate_models(&settings.models, &source.models)?;
    ensure!(!settings.enabled || !source.is_demo, "VERIFY_DEMO");
    Ok(())
}

/// Caller holds the source write transaction; cancellation commits with both records.
pub(crate) fn write_settings(
    connection: &Connection,
    id: &str,
    settings: &VerificationSettings,
) -> Result<()> {
    let models = serde_json::to_string(&settings.models).map_err(db_error)?;
    connection
        .execute(
            "UPDATE verification_settings SET enabled = ?2, models = ?3 WHERE source_id = ?1",
            params![id, settings.enabled, models],
        )
        .map_err(db_error)?;
    let mut statement = connection.prepare(&format!("SELECT {JOB_COLUMNS} FROM verification_jobs WHERE source_id = ?1 AND automatic = 1 AND status IN ('queued', 'running')")).map_err(db_error)?;
    let jobs = statement
        .query_map([id], read_job)
        .map_err(db_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error)?;
    drop(statement);
    for job in jobs {
        if !settings.enabled || !settings.models.contains(&job.model) {
            connection
                .execute(
                    "UPDATE verification_jobs SET status = 'cancelled' WHERE id = ?1",
                    [&job.id],
                )
                .map_err(db_error)?;
        }
    }
    Ok(())
}

impl Store {
    pub fn verification_settings(&self, id: &str) -> Result<VerificationSettings> {
        read_settings(&*self.connection()?, id)
    }
    pub fn set_verification_settings(
        &self,
        id: &str,
        settings: &VerificationSettings,
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let probe = read_probe(&tx, id)?.ok_or_else(|| anyhow!("VERIFY_SOURCE_NOT_FOUND"))?;
        validate_settings(settings, &probe.record.source)?;
        write_settings(&tx, id, settings)?;
        tx.commit().map_err(db_error)
    }
    /// One SQL row contains both the credentials/configuration snapshot and revision.
    pub fn probe_source(&self, id: &str) -> Result<Option<ProbeSource>> {
        read_probe(&*self.connection()?, id)
    }
    pub fn verification_state(&self, id: &str) -> Result<VerificationState> {
        let mut connection = self.connection()?;
        let tx = connection.transaction().map_err(db_error)?;
        let probe = read_probe(&tx, id)?.ok_or_else(|| anyhow!("VERIFY_SOURCE_NOT_FOUND"))?;
        let mut statement = tx.prepare("SELECT source_id, model, revision, status, checked_at, duration_ms, request_id, error_code FROM verification_checks WHERE source_id = ?1 ORDER BY model").map_err(db_error)?;
        let checks = statement
            .query_map([id], |row| {
                let revision: u64 = row.get(2)?;
                Ok(ModelCheck {
                    source_id: row.get(0)?,
                    model: row.get(1)?,
                    revision,
                    status: if revision != probe.revision {
                        "stale".into()
                    } else {
                        row.get(3)?
                    },
                    checked_at: row.get(4)?,
                    duration_ms: row.get(5)?,
                    request_id: row.get(6)?,
                    error_code: row.get(7)?,
                })
            })
            .map_err(db_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error)?;
        drop(statement);
        let state = VerificationState {
            settings: read_settings(&tx, id)?,
            revision: probe.revision,
            checks,
            batches: read_batches(&tx, id)?,
            automatic_attempts_today: attempts_today(&tx, id)?,
            daily_limit: DAILY_LIMIT,
        };
        tx.commit().map_err(db_error)?;
        Ok(state)
    }
    pub fn enqueue_verification(
        &self,
        id: &str,
        revision: u64,
        models: &[String],
        trigger: &str,
        automatic: bool,
    ) -> Result<Option<VerificationBatch>> {
        let mut connection = self.connection()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let Some(probe) = read_probe(&tx, id)? else {
            return Ok(None);
        };
        validate_models(models, &probe.record.source.models)?;
        if !probe.record.source.enabled || revision != probe.revision || models.is_empty() {
            return Ok(None);
        }
        if automatic {
            let settings = read_settings(&tx, id)?;
            if probe.record.source.is_demo
                || !settings.enabled
                || !models.iter().all(|m| settings.models.contains(m))
            {
                return Ok(None);
            }
        }
        let mut admitted = Vec::new();
        for model in models {
            let active: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM verification_jobs WHERE source_id = ?1 AND revision = ?2 AND model = ?3 AND status IN ('queued','running'))", params![id, revision, model], |row| row.get(0)).map_err(db_error)?;
            let checked: bool = automatic && tx.query_row("SELECT EXISTS(SELECT 1 FROM verification_checks WHERE source_id = ?1 AND revision = ?2 AND model = ?3)", params![id, revision, model], |row| row.get(0)).map_err(db_error)?;
            if !active && !checked {
                admitted.push(model);
            }
        }
        if admitted.is_empty() {
            return Ok(None);
        }
        let outstanding: usize = tx
            .query_row(
                "SELECT count(*) FROM verification_jobs WHERE status IN ('queued','running')",
                [],
                |row| row.get(0),
            )
            .map_err(db_error)?;
        ensure!(
            outstanding + admitted.len() <= QUEUE_LIMIT,
            "VERIFY_QUEUE_FULL"
        );
        if automatic {
            ensure!(
                attempts_today(&tx, id)? + admitted.len() <= DAILY_LIMIT,
                "VERIFY_LIMIT"
            );
            tx.execute("INSERT INTO verification_daily_admissions(source_id, day, attempts) VALUES (?1, ?2, ?3) ON CONFLICT(source_id, day) DO UPDATE SET attempts = attempts + excluded.attempts", params![id, now_ms() / DAY_MS, admitted.len()]).map_err(db_error)?;
        }
        let batch_id = identifier();
        let created_at = now_ms();
        tx.execute("INSERT INTO verification_batches(id, source_id, trigger, created_at) VALUES (?1, ?2, ?3, ?4)", params![batch_id, id, trigger, created_at]).map_err(db_error)?;
        for model in admitted {
            tx.execute("INSERT INTO verification_jobs(id, batch_id, source_id, model, revision, automatic, status, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'queued', ?7)", params![identifier(), batch_id, id, model, revision, automatic, created_at]).map_err(db_error)?;
        }
        let batch = read_batch(&tx, id, &batch_id, trigger.into(), created_at)?;
        tx.commit().map_err(db_error)?;
        Ok(Some(batch))
    }
    /// Reclaim jobs whose worker died or whose completion write never landed.
    ///
    /// A row that never leaves `running` occupies a worker slot forever, and
    /// global capacity is only two — two such rows stop verification entirely.
    /// Reclaimed jobs are **failed**, never requeued: repairing the queue must
    /// not re-query an upstream by itself.
    fn reclaim_expired_leases(&self, tx: &rusqlite::Transaction<'_>) -> Result<()> {
        let cutoff = gateway_domain::now_ms().saturating_sub(VERIFICATION_LEASE_MS) as i64;
        tx.execute(
            "UPDATE verification_jobs SET status = 'failed', error_code = 'verification_lease_expired'
             WHERE status = 'running' AND COALESCE(running_at, 0) <= ?1",
            [cutoff],
        )
        .map_err(db_error)?;
        Ok(())
    }

    pub fn claim_verification_job(&self) -> Result<Option<VerificationJob>> {
        let mut connection = self.connection()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        self.reclaim_expired_leases(&tx)?;
        let mut statement = tx.prepare(&format!("SELECT {JOB_COLUMNS} FROM verification_jobs WHERE status = 'queued' ORDER BY created_at, rowid")).map_err(db_error)?;
        let jobs = statement
            .query_map([], read_job)
            .map_err(db_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_error)?;
        drop(statement);
        let mut eligible = Vec::new();
        for job in jobs {
            if permitted(&tx, &job)? {
                eligible.push(job);
            } else {
                tx.execute("UPDATE verification_jobs SET status = 'cancelled' WHERE id = ?1 AND status = 'queued'", [&job.id]).map_err(db_error)?;
            }
        }
        let running: usize = tx
            .query_row(
                "SELECT count(*) FROM verification_jobs WHERE status = 'running'",
                [],
                |row| row.get(0),
            )
            .map_err(db_error)?;
        let mut claimed = None;
        if running < 2 {
            for mut job in eligible {
                let source_running: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM verification_jobs WHERE source_id = ?1 AND status = 'running')", [&job.source_id], |row| row.get(0)).map_err(db_error)?;
                if !source_running {
                    tx.execute("UPDATE verification_jobs SET status = 'running', running_at = ?2 WHERE id = ?1 AND status = 'queued'", params![&job.id, gateway_domain::now_ms() as i64]).map_err(db_error)?;
                    job.status = "running".into();
                    claimed = Some(job);
                    break;
                }
            }
        }
        tx.commit().map_err(db_error)?;
        Ok(claimed)
    }
    /// Poll at the worker's cancellation interval; a cancelled job never becomes current again.
    pub fn job_current(&self, job: &VerificationJob) -> Result<bool> {
        let mut connection = self.connection()?;
        let tx = connection.transaction().map_err(db_error)?;
        let result = current(&tx, job)?;
        tx.commit().map_err(db_error)?;
        Ok(result)
    }
    pub fn verification_job_current(&self, job: &VerificationJob) -> Result<bool> {
        self.job_current(job)
    }
    pub fn complete_verification_job(
        &self,
        job: &VerificationJob,
        check: &ModelCheck,
    ) -> Result<bool> {
        let mut connection = self.connection()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        if !current(&tx, job)? {
            // Leave cancellation/interruption untouched, including late worker results.
            tx.execute("UPDATE verification_jobs SET status = 'cancelled' WHERE id = ?1 AND status = 'running'", [&job.id]).map_err(db_error)?;
            tx.commit().map_err(db_error)?;
            return Ok(false);
        }
        ensure!(
            check.source_id == job.source_id
                && check.model == job.model
                && check.revision == job.revision,
            "VERIFY_CHECK"
        );
        ensure!(
            !check.status.is_empty()
                && !matches!(
                    check.status.as_str(),
                    "queued" | "running" | "cancelled" | "interrupted" | "stale"
                ),
            "VERIFY_CHECK"
        );
        tx.execute("INSERT INTO verification_checks(source_id, model, revision, status, checked_at, duration_ms, request_id, error_code) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(source_id, model) DO UPDATE SET revision = excluded.revision, status = excluded.status, checked_at = excluded.checked_at, duration_ms = excluded.duration_ms, request_id = excluded.request_id, error_code = excluded.error_code",
            params![check.source_id, check.model, check.revision, check.status, check.checked_at, check.duration_ms, check.request_id, check.error_code]).map_err(db_error)?;
        tx.execute("UPDATE verification_jobs SET status = ?2, request_id = ?3, error_code = ?4 WHERE id = ?1 AND status = 'running'", params![job.id, check.status, check.request_id, check.error_code]).map_err(db_error)?;
        if matches!(
            check.error_code.as_deref(),
            Some(
                "upstream_authentication_failed"
                    | "upstream_quota_exceeded"
                    | "source_secret_missing"
                    | "source_secret_invalid"
            )
        ) {
            tx.execute("UPDATE verification_jobs SET status = 'cancelled' WHERE batch_id = ?1 AND status = 'queued'", [&job.batch_id]).map_err(db_error)?;
        }
        tx.commit().map_err(db_error)?;
        Ok(true)
    }
    pub fn cancel_verification(&self, id: &str, batch: Option<&str>) -> Result<usize> {
        self.connection()?.execute("UPDATE verification_jobs SET status = 'cancelled' WHERE source_id = ?1 AND (?2 IS NULL OR batch_id = ?2) AND status IN ('queued','running')", params![id, batch]).map_err(db_error)
    }
    /// Explicit startup operation: durable work is interrupted, never replayed/retried.
    pub fn interrupt_verification(&self) -> Result<()> {
        self.connection()?.execute("UPDATE verification_jobs SET status = 'interrupted' WHERE status IN ('queued','running')", []).map_err(db_error)?;
        Ok(())
    }
    pub fn batches(&self, id: &str) -> Result<Vec<VerificationBatch>> {
        let mut connection = self.connection()?;
        let tx = connection.transaction().map_err(db_error)?;
        let batches = read_batches(&tx, id)?;
        tx.commit().map_err(db_error)?;
        Ok(batches)
    }
}

#[cfg(test)]
#[path = "verification_tests.rs"]
mod tests;
