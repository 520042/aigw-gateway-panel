//! Per-source model metadata.
//!
//! `sources.models` is the compatibility list every older reader uses. This
//! table adds the fields a catalogue actually publishes and remembers a model
//! that disappeared from the upstream list as `deprecated` instead of deleting
//! the row: a route or a verification result that names it must not vanish
//! silently.
use crate::Store;
use anyhow::{anyhow, Result};
use rusqlite::{params, OptionalExtension};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceModel {
    pub source_id: String,
    pub model: String,
    pub display_name: Option<String>,
    pub owned_by: Option<String>,
    pub reasoning: bool,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub modalities: Vec<String>,
    pub kind: String,
    pub free: bool,
    /// `static`, `manual` or `synced`.
    pub origin: String,
    /// `available` or `deprecated`.
    pub status: String,
    pub fetched_at: Option<u64>,
    pub first_seen_at: u64,
    pub last_seen_at: u64,
    pub deprecated_at: Option<u64>,
}

impl Store {
    /// Insert or refresh catalogue rows.
    ///
    /// When `synced` is true the upstream list is authoritative: rows that are
    /// no longer listed become `deprecated` (with the first time noticed) instead
    /// of being removed. A seed from an operator-edited list is not authoritative,
    /// so it never deprecates another row.
    pub fn upsert_source_models(
        &self,
        source_id: &str,
        models: &[SourceModel],
        synced: bool,
        now: u64,
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("source model update failed"))?;
        for model in models {
            let modalities = serde_json::to_string(&model.modalities)
                .map_err(|_| anyhow!("source model update failed"))?;
            transaction
                .execute(
                    "INSERT INTO source_models
                         (source_id, model, display_name, owned_by, reasoning, context_window,
                          max_output_tokens, modalities, kind, free, origin, status, fetched_at,
                          first_seen_at, last_seen_at, deprecated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'available', ?12, ?13, ?13, NULL)
                     ON CONFLICT(source_id, model) DO UPDATE SET
                         display_name = excluded.display_name,
                         owned_by = excluded.owned_by,
                         reasoning = excluded.reasoning,
                         context_window = excluded.context_window,
                         max_output_tokens = excluded.max_output_tokens,
                         modalities = excluded.modalities,
                         kind = excluded.kind,
                         free = excluded.free,
                         origin = excluded.origin,
                         status = 'available',
                         fetched_at = excluded.fetched_at,
                         last_seen_at = excluded.last_seen_at,
                         deprecated_at = NULL",
                    params![
                        source_id,
                        model.model,
                        model.display_name,
                        model.owned_by,
                        model.reasoning as i64,
                        model.context_window.map(|value| value as i64),
                        model.max_output_tokens.map(|value| value as i64),
                        modalities,
                        model.kind,
                        model.free as i64,
                        model.origin,
                        model.fetched_at.map(|value| value as i64),
                        now as i64,
                    ],
                )
                .map_err(|_| anyhow!("source model update failed"))?;
        }
        if synced {
            let keep: Vec<&str> = models.iter().map(|model| model.model.as_str()).collect();
            let placeholders = std::iter::repeat_n("?", keep.len())
                .collect::<Vec<_>>()
                .join(", ");
            let sql = if keep.is_empty() {
                "UPDATE source_models
                 SET status = 'deprecated', deprecated_at = COALESCE(deprecated_at, ?2)
                 WHERE source_id = ?1 AND status = 'available'"
                    .to_owned()
            } else {
                format!(
                    "UPDATE source_models
                     SET status = 'deprecated', deprecated_at = COALESCE(deprecated_at, ?2)
                     WHERE source_id = ?1 AND status = 'available'
                       AND model NOT IN ({placeholders})"
                )
            };
            let mut values: Vec<Box<dyn rusqlite::ToSql>> =
                vec![Box::new(source_id.to_owned()), Box::new(now as i64)];
            for model in &keep {
                values.push(Box::new((*model).to_owned()));
            }
            let refs: Vec<&dyn rusqlite::ToSql> =
                values.iter().map(|value| value.as_ref()).collect();
            transaction
                .execute(&sql, refs.as_slice())
                .map_err(|_| anyhow!("source model update failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("source model update failed"))
    }

    pub fn source_models(&self, source_id: &str) -> Result<Vec<SourceModel>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, model, display_name, owned_by, reasoning, context_window,
                        max_output_tokens, modalities, kind, free, origin, status, fetched_at,
                        first_seen_at, last_seen_at, deprecated_at
                 FROM source_models WHERE source_id = ?1 ORDER BY model",
            )
            .map_err(|_| anyhow!("source model query failed"))?;
        let rows = statement
            .query_map([source_id], row_to_model)
            .map_err(|_| anyhow!("source model query failed"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("source model query failed"))
    }

    /// Mark one model as no longer offered, keeping its row for bindings.
    pub fn deprecate_source_model(&self, source_id: &str, model: &str, now: u64) -> Result<()> {
        self.connection()?
            .execute(
                "UPDATE source_models
                 SET status = 'deprecated', deprecated_at = COALESCE(deprecated_at, ?3)
                 WHERE source_id = ?1 AND model = ?2 AND status = 'available'",
                params![source_id, model, now as i64],
            )
            .map_err(|_| anyhow!("source model update failed"))?;
        Ok(())
    }

    /// Replace one account's catalogue rows with a successful fresh sync.
    pub fn replace_source_account_models(
        &self,
        source_id: &str,
        account_id: &str,
        models: &[String],
        now: u64,
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("source account model update failed"))?;
        transaction
            .execute(
                "DELETE FROM source_account_models WHERE source_id = ?1 AND account_id = ?2",
                params![source_id, account_id],
            )
            .map_err(|_| anyhow!("source account model update failed"))?;
        for model in models {
            transaction
                .execute(
                    "INSERT INTO source_account_models (source_id, account_id, model, seen_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![source_id, account_id, model, now as i64],
                )
                .map_err(|_| anyhow!("source account model update failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("source account model update failed"))
    }

    /// Distinct models any bound account has listed, in stable order.
    pub fn source_account_model_union(&self, source_id: &str) -> Result<Vec<String>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT DISTINCT model FROM source_account_models
                 WHERE source_id = ?1 ORDER BY model",
            )
            .map_err(|_| anyhow!("source account model query failed"))?;
        let rows = statement
            .query_map([source_id], |row| row.get(0))
            .map_err(|_| anyhow!("source account model query failed"))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()
            .map_err(|_| anyhow!("source account model query failed"))
    }

    /// Model count per account, for the pool view. Accounts with no successful
    /// sync are absent; the caller treats that as zero/unknown.
    pub fn source_account_model_counts(&self, source_id: &str) -> Result<Vec<(String, u64)>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT account_id, COUNT(*) FROM source_account_models
                 WHERE source_id = ?1 GROUP BY account_id ORDER BY account_id",
            )
            .map_err(|_| anyhow!("source account model query failed"))?;
        let rows = statement
            .query_map([source_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
            })
            .map_err(|_| anyhow!("source account model query failed"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("source account model query failed"))
    }

    pub fn source_model(&self, source_id: &str, model: &str) -> Result<Option<SourceModel>> {
        self.connection()?
            .query_row(
                "SELECT source_id, model, display_name, owned_by, reasoning, context_window,
                        max_output_tokens, modalities, kind, free, origin, status, fetched_at,
                        first_seen_at, last_seen_at, deprecated_at
                 FROM source_models WHERE source_id = ?1 AND model = ?2",
                params![source_id, model],
                row_to_model,
            )
            .optional()
            .map_err(|_| anyhow!("source model query failed"))
    }
}

fn row_to_model(row: &rusqlite::Row<'_>) -> rusqlite::Result<SourceModel> {
    let modalities: String = row.get(7)?;
    Ok(SourceModel {
        source_id: row.get(0)?,
        model: row.get(1)?,
        display_name: row.get(2)?,
        owned_by: row.get(3)?,
        reasoning: row.get::<_, i64>(4)? != 0,
        context_window: row.get::<_, Option<i64>>(5)?.map(|value| value as u64),
        max_output_tokens: row.get::<_, Option<i64>>(6)?.map(|value| value as u64),
        modalities: serde_json::from_str(&modalities).unwrap_or_else(|_| vec!["text".into()]),
        kind: row.get(8)?,
        free: row.get::<_, i64>(9)? != 0,
        origin: row.get(10)?,
        status: row.get(11)?,
        fetched_at: row.get::<_, Option<i64>>(12)?.map(|value| value as u64),
        first_seen_at: row.get::<_, i64>(13)? as u64,
        last_seen_at: row.get::<_, i64>(14)? as u64,
        deprecated_at: row.get::<_, Option<i64>>(15)?.map(|value| value as u64),
    })
}
