//! Cached allowance readings and per-(connection, model) cooldowns.
//!
//! Both are small tables read on the routing path, so they live beside the
//! group storage rather than in a subsystem of their own. Neither holds a
//! credential: an allowance reading is the vendor's own quota numbers and a
//! cooldown is a timestamp plus a stable reason code.
use crate::Store;
use anyhow::{anyhow, Result};
use rusqlite::{params, OptionalExtension};

/// One cached allowance reading.
///
/// `windows` is the package's JSON kept verbatim: a new window field reaches
/// the console without a migration, and the normaliser in the control crate is
/// the only place that decides what a window means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowanceReading {
    pub connection_id: String,
    pub read_at: u64,
    /// `package`, `borrowed:<package id>`, or `none`.
    pub provenance: String,
    pub plan: Option<String>,
    pub windows: String,
    /// Why the last refresh failed. A failed refresh keeps the previous
    /// `windows`: "we could not ask" is not "the account has nothing left".
    pub error: Option<String>,
}

/// One hourly point of an allowance trend.
///
/// `left_share` is `None` when the vendor gave no share: that is not zero, and a
/// chart that draws it as zero would report an empty account we never measured.
#[derive(Debug, Clone, PartialEq)]
pub struct AllowanceHour {
    pub connection_id: String,
    pub hour: u64,
    pub read_at: u64,
    pub left_share: Option<f64>,
    pub expires_at: Option<u64>,
    pub spent: bool,
    pub balance: Option<f64>,
    pub balance_unit: Option<String>,
}

impl Store {
    /// Every cached reading, for the in-process snapshot loaded at startup.
    pub fn connection_allowances(&self) -> Result<Vec<AllowanceReading>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT connection_id, read_at, provenance, plan, windows, error
                 FROM connection_allowances ORDER BY connection_id",
            )
            .map_err(|_| anyhow!("allowance query failed"))?;
        let rows = statement
            .query_map([], |row| {
                Ok(AllowanceReading {
                    connection_id: row.get(0)?,
                    read_at: row.get::<_, i64>(1)?.max(0) as u64,
                    provenance: row.get(2)?,
                    plan: row.get(3)?,
                    windows: row.get(4)?,
                    error: row.get(5)?,
                })
            })
            .map_err(|_| anyhow!("allowance query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("allowance record invalid"))?;
        Ok(rows)
    }

    pub fn connection_allowance(&self, connection_id: &str) -> Result<Option<AllowanceReading>> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT connection_id, read_at, provenance, plan, windows, error
                 FROM connection_allowances WHERE connection_id = ?1",
                [connection_id],
                |row| {
                    Ok(AllowanceReading {
                        connection_id: row.get(0)?,
                        read_at: row.get::<_, i64>(1)?.max(0) as u64,
                        provenance: row.get(2)?,
                        plan: row.get(3)?,
                        windows: row.get(4)?,
                        error: row.get(5)?,
                    })
                },
            )
            .optional()
            .map_err(|_| anyhow!("allowance query failed"))
    }

    /// Store one reading. `error` is recorded alongside, not instead of, the
    /// previous windows when the refresh failed.
    pub fn save_connection_allowance(&self, reading: &AllowanceReading) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO connection_allowances
                     (connection_id, read_at, provenance, plan, windows, error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(connection_id) DO UPDATE SET
                     read_at = excluded.read_at,
                     provenance = excluded.provenance,
                     plan = excluded.plan,
                     windows = excluded.windows,
                     error = excluded.error",
                params![
                    reading.connection_id,
                    reading.read_at as i64,
                    reading.provenance,
                    reading.plan,
                    reading.windows,
                    reading.error,
                ],
            )
            .map_err(|_| anyhow!("allowance save failed"))?;
        Ok(())
    }

    /// Record only the failure, keeping the last good reading.
    pub fn note_connection_allowance_error(&self, connection_id: &str, error: &str) -> Result<()> {
        self.connection()?
            .execute(
                "UPDATE connection_allowances SET error = ?2 WHERE connection_id = ?1",
                params![connection_id, error],
            )
            .map_err(|_| anyhow!("allowance error save failed"))?;
        Ok(())
    }

    /// Record one hourly point of a connection's allowance trend.
    ///
    /// `hour` is the caller's `read_at / 3_600_000`, so the storage layer never
    /// has to agree with control about what an hour is. The upsert keeps one row
    /// per hour: a five-minute refresh writes about twelve samples and the last
    /// one wins, which is what "the allowance at 14:00" should mean.
    #[allow(clippy::too_many_arguments)]
    pub fn save_allowance_hour(
        &self,
        connection_id: &str,
        hour: u64,
        read_at: u64,
        left_share: Option<f64>,
        expires_at: Option<u64>,
        spent: bool,
        balance: Option<(f64, String)>,
    ) -> Result<()> {
        let (amount, unit) = match balance {
            Some((amount, unit)) => (Some(amount), Some(unit)),
            None => (None, None),
        };
        self.connection()?
            .execute(
                "INSERT INTO connection_allowance_history
                     (connection_id, hour, read_at, left_share, expires_at, spent,
                      balance, balance_unit)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(connection_id, hour) DO UPDATE SET
                     read_at = excluded.read_at,
                     left_share = excluded.left_share,
                     expires_at = excluded.expires_at,
                     spent = excluded.spent,
                     balance = excluded.balance,
                     balance_unit = excluded.balance_unit",
                params![
                    connection_id,
                    hour as i64,
                    read_at as i64,
                    left_share,
                    expires_at.map(|value| value as i64),
                    spent as i64,
                    amount,
                    unit,
                ],
            )
            .map_err(|_| anyhow!("allowance history save failed"))?;
        Ok(())
    }

    /// Every trend point at or after `since_hour`, grouped by connection.
    ///
    /// One query grouped in memory, the same shape as
    /// `provider_connection_models_all`: the reader wants a curve per
    /// connection, and asking per connection would make the console's overview
    /// pay one query per configured upstream.
    pub fn allowance_history(
        &self,
        since_hour: u64,
    ) -> Result<std::collections::HashMap<String, Vec<AllowanceHour>>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT connection_id, hour, read_at, left_share, expires_at, spent,
                        balance, balance_unit
                 FROM connection_allowance_history
                 WHERE hour >= ?1
                 ORDER BY connection_id, hour",
            )
            .map_err(|_| anyhow!("allowance history query failed"))?;
        let rows = statement
            .query_map([since_hour as i64], |row| {
                Ok(AllowanceHour {
                    connection_id: row.get(0)?,
                    hour: row.get::<_, i64>(1)?.max(0) as u64,
                    read_at: row.get::<_, i64>(2)?.max(0) as u64,
                    left_share: row.get(3)?,
                    expires_at: row
                        .get::<_, Option<i64>>(4)?
                        .map(|value| value.max(0) as u64),
                    spent: row.get::<_, i64>(5)? != 0,
                    balance: row.get(6)?,
                    balance_unit: row.get(7)?,
                })
            })
            .map_err(|_| anyhow!("allowance history query failed"))?;
        let mut grouped: std::collections::HashMap<String, Vec<AllowanceHour>> =
            std::collections::HashMap::new();
        for row in rows {
            let point = row.map_err(|_| anyhow!("allowance history record invalid"))?;
            grouped
                .entry(point.connection_id.clone())
                .or_default()
                .push(point);
        }
        Ok(grouped)
    }

    /// Drop trend points older than `before_hour`, returning how many went.
    ///
    /// The cap is enforced on write rather than by a background job so a long
    /// downtime cannot leave a table that grows back to its old size. The count
    /// is returned because "0 rows pruned" and "the prune never ran" must be
    /// distinguishable when someone asks why the table is large.
    pub fn prune_allowance_history(&self, before_hour: u64) -> Result<usize> {
        self.connection()?
            .execute(
                "DELETE FROM connection_allowance_history WHERE hour < ?1",
                [before_hour as i64],
            )
            .map_err(|_| anyhow!("allowance history prune failed"))
    }

    /// A connection is removed: its reading and cooldowns go with it.
    pub fn delete_connection_allowance(&self, connection_id: &str) -> Result<()> {
        let connection = self.connection()?;
        connection
            .execute(
                "DELETE FROM connection_allowances WHERE connection_id = ?1",
                [connection_id],
            )
            .map_err(|_| anyhow!("allowance delete failed"))?;
        connection
            .execute(
                "DELETE FROM connection_cooldowns WHERE connection_id = ?1",
                [connection_id],
            )
            .map_err(|_| anyhow!("cooldown delete failed"))?;
        Ok(())
    }

    /// Until when this (connection, model) is cooling, and why.
    ///
    /// An expired row reads as eligible; it is left in place so the console can
    /// still say why it rested, the same way the account pool does.
    pub fn connection_cooling(
        &self,
        connection_id: &str,
        model: &str,
    ) -> Result<Option<(u64, String)>> {
        let row: Option<(i64, String)> = self
            .connection()?
            .query_row(
                "SELECT until_ms, reason FROM connection_cooldowns
                 WHERE connection_id = ?1 AND model = ?2",
                params![connection_id, model],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| anyhow!("cooldown query failed"))?;
        Ok(row.map(|(until, reason)| (until.max(0) as u64, reason)))
    }

    /// Every live cooldown for one group's members, as `(connection, model) ->
    /// (until, reason)`. One query instead of one per member: a `free` group can
    /// hold thousands of members and the routing path calls this on every miss.
    pub fn live_connection_cooldowns(
        &self,
        now: u64,
    ) -> Result<std::collections::HashMap<(String, String), (u64, String)>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT connection_id, model, until_ms, reason FROM connection_cooldowns
                 WHERE until_ms > ?1",
            )
            .map_err(|_| anyhow!("cooldown query failed"))?;
        let rows = statement
            .query_map([now as i64], |row| {
                Ok((
                    (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
                    (
                        row.get::<_, i64>(2)?.max(0) as u64,
                        row.get::<_, String>(3)?,
                    ),
                ))
            })
            .map_err(|_| anyhow!("cooldown query failed"))?
            .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()
            .map_err(|_| anyhow!("cooldown record invalid"))?;
        Ok(rows)
    }

    pub fn set_connection_cooldown(
        &self,
        connection_id: &str,
        model: &str,
        until_ms: u64,
        reason: &str,
        updated_at: u64,
    ) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO connection_cooldowns
                     (connection_id, model, until_ms, reason, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(connection_id, model) DO UPDATE SET
                     until_ms = excluded.until_ms,
                     reason = excluded.reason,
                     updated_at = excluded.updated_at",
                params![
                    connection_id,
                    model,
                    until_ms as i64,
                    reason,
                    updated_at as i64
                ],
            )
            .map_err(|_| anyhow!("cooldown save failed"))?;
        Ok(())
    }

    pub fn clear_connection_cooldown(&self, connection_id: &str, model: &str) -> Result<()> {
        self.connection()?
            .execute(
                "DELETE FROM connection_cooldowns WHERE connection_id = ?1 AND model = ?2",
                params![connection_id, model],
            )
            .map_err(|_| anyhow!("cooldown clear failed"))?;
        Ok(())
    }

    /// When each connection last served a successful request, for the `rotate`
    /// strategy. One query over the retained request rows; a connection that has
    /// never served is simply absent, which `rotate` reads as "least recently
    /// used" and tries first.
    ///
    /// Ties on `created_at` are broken by `rowid` so two requests written in the
    /// same millisecond still order by insertion. The returned value packs the
    /// millisecond timestamp and rowid into one `u64`; callers only compare it.
    pub fn last_used_by_connection(&self) -> Result<std::collections::HashMap<String, u64>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, MAX(created_at), MAX(rowid) FROM requests
                 WHERE status = 'success' GROUP BY source_id",
            )
            .map_err(|_| anyhow!("last used query failed"))?;
        let rows = statement
            .query_map([], |row| {
                let used: i64 = row.get(1)?;
                let rowid: i64 = row.get(2)?;
                Ok((
                    row.get::<_, String>(0)?,
                    ((used.max(0) as u64) << 20) | (rowid.max(0) as u64 & 0xF_FFFF),
                ))
            })
            .map_err(|_| anyhow!("last used query failed"))?
            .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()
            .map_err(|_| anyhow!("last used record invalid"))?;
        Ok(rows)
    }
}
