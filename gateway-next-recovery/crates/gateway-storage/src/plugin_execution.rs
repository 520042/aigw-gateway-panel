//! Reconciliation between the plugin catalog loaded at startup and the stored
//! per-source verification state.
//!
//! A source is verified against a plugin's *executable* semantics. When those
//! semantics change for the same plugin id (a manifest edited between restarts),
//! previously "available" checks must stop counting as current. Revision-based
//! invalidation already exists for source edits, so this module reuses it instead
//! of introducing a second notion of freshness.
//!
//! The reconciliation never probes an upstream, never spends a daily admission
//! and never writes a whole source row from a stale in-memory snapshot: it reads
//! the current database state inside one immediate transaction.

use crate::{verification::db_error, Store};
use anyhow::{anyhow, Result};
use gateway_domain::now_ms;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use std::collections::{BTreeMap, BTreeSet};

/// Plugin identity recorded for sources whose adapter is not in the catalog.
pub const MISSING_PLUGIN_IDENTITY: &str = "exec-v1:missing-plugin";

impl Store {
    /// Align stored plugin identities with `identities` (plugin id → identity).
    ///
    /// Only sources whose bound plugin identity actually changed are touched:
    /// their revision advances, queued/running jobs are cancelled and the
    /// transient "verified" status is reset. Historic checks stay in the table
    /// and are reported as stale through the existing revision comparison.
    ///
    /// Returns the number of sources whose verification state was invalidated.
    pub fn reconcile_plugin_execution(
        &self,
        identities: &BTreeMap<String, String>,
    ) -> Result<usize> {
        for value in identities.values() {
            if value.is_empty() || value.len() > 128 {
                return Err(anyhow!("PLUGIN_IDENTITY_INVALID"));
            }
        }
        let mut connection = self.connection()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;

        let mut stored: BTreeMap<String, String> = BTreeMap::new();
        {
            let mut statement = tx
                .prepare("SELECT plugin_id, identity FROM plugin_execution_identities")
                .map_err(db_error)?;
            let rows = statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(db_error)?;
            for row in rows {
                let (plugin_id, identity) = row.map_err(db_error)?;
                stored.insert(plugin_id, identity);
            }
        }

        // Sources currently bound in the database, not a caller-provided snapshot.
        let mut bound: BTreeMap<String, Vec<String>> = BTreeMap::new();
        {
            let mut statement = tx
                .prepare("SELECT id, plugin_id, is_demo FROM sources ORDER BY id")
                .map_err(db_error)?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, bool>(2)?,
                    ))
                })
                .map_err(db_error)?;
            for row in rows {
                let (source_id, plugin_id, is_demo) = row.map_err(db_error)?;
                if !is_demo {
                    bound.entry(plugin_id).or_default().push(source_id);
                }
            }
        }

        // Replace the remembered identities first so a repeated restart with the
        // same catalog is a no-op, including for plugins without sources yet.
        let now = now_ms();
        let mut known: BTreeSet<String> = identities.keys().cloned().collect();
        known.extend(bound.keys().cloned());
        known.extend(stored.keys().cloned());
        let mut invalidated = 0usize;
        for plugin_id in &known {
            let current = identities
                .get(plugin_id)
                .cloned()
                .unwrap_or_else(|| MISSING_PLUGIN_IDENTITY.to_owned());
            let previous = stored.get(plugin_id);
            if previous.map(String::as_str) == Some(current.as_str()) {
                continue;
            }
            tx.execute(
                "INSERT INTO plugin_execution_identities (plugin_id, identity, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(plugin_id) DO UPDATE SET identity = excluded.identity,
                     updated_at = excluded.updated_at",
                params![plugin_id, current, now],
            )
            .map_err(db_error)?;
            // First sighting of an unknown identity is conservative: an older
            // database may hold checks we cannot prove were made under it.
            for source_id in bound.get(plugin_id).map(Vec::as_slice).unwrap_or_default() {
                invalidate_source(&tx, source_id)?;
                invalidated += 1;
            }
        }
        // Forget identities for plugins that no longer exist anywhere so the table
        // cannot grow without bound; the next sighting is validated again.
        for plugin_id in stored.keys() {
            if !known.contains(plugin_id) {
                tx.execute(
                    "DELETE FROM plugin_execution_identities WHERE plugin_id = ?1",
                    [plugin_id],
                )
                .map_err(db_error)?;
            }
        }
        tx.commit().map_err(db_error)?;
        Ok(invalidated)
    }

    /// Recorded identity for one plugin, for diagnostics and tests.
    pub fn plugin_execution_identity(&self, plugin_id: &str) -> Result<Option<String>> {
        self.connection()?
            .query_row(
                "SELECT identity FROM plugin_execution_identities WHERE plugin_id = ?1",
                [plugin_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)
    }
}

fn invalidate_source(tx: &rusqlite::Transaction<'_>, source_id: &str) -> Result<()> {
    tx.execute(
        "UPDATE sources
            SET config_revision = config_revision + 1,
                status = CASE WHEN status = 'demo' THEN status ELSE 'untested' END,
                last_error = NULL
          WHERE id = ?1",
        [source_id],
    )
    .map_err(db_error)?;
    tx.execute(
        "UPDATE verification_jobs SET status = 'cancelled'
          WHERE source_id = ?1 AND status IN ('queued', 'running')",
        [source_id],
    )
    .map_err(db_error)?;
    // Cancelled jobs keep their own history and the batch is derived from them;
    // nothing is re-queued, so no upstream request is implied.
    Ok(())
}
