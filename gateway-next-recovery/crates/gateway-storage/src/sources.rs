use crate::Store;
use anyhow::{anyhow, ensure, Result};
use gateway_domain::{now_ms, AuthKind, Source, SourceRecord};
use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};

// `plugin_id` is appended last so adding it did not renumber any column that
// existed before it. The positions below are shared with every query in this
// crate; they are named so a future column cannot silently shift the ciphertext
// slot (which would read the plugin id as a ciphertext).
pub(crate) const SOURCE_COLUMNS: &str = "id, name, base_url, auth_kind, enabled, allow_private,
    is_demo, models, encrypted_secret IS NOT NULL, status, last_error, updated_at, plugin_id,
    provider_id";

/// `plugin_id` within `SOURCE_COLUMNS`.
pub(crate) const PLUGIN_ID_INDEX: usize = 12;
/// `provider_id` within `SOURCE_COLUMNS`.
pub(crate) const PROVIDER_ID_INDEX: usize = 13;
/// `encrypted_secret` in a query selecting `SOURCE_COLUMNS, encrypted_secret`.
///
/// One past the last `SOURCE_COLUMNS` entry. Adding a column shifted this and the
/// constant below, and leaving them stale made every read of a source row fail as
/// `STORAGE_ERROR` — the reason the trailing indexes are stated as offsets rather
/// than as their own counters.
pub(crate) const ENCRYPTED_SECRET_INDEX: usize = 14;
/// `config_revision` in a query selecting `SOURCE_COLUMNS, encrypted_secret, config_revision`.
pub(crate) const CONFIG_REVISION_INDEX: usize = 15;

impl Store {
    pub fn sources(&self) -> Result<Vec<Source>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {SOURCE_COLUMNS} FROM sources ORDER BY updated_at DESC, id"
            ))
            .map_err(|_| anyhow!("source query failed"))?;
        let result = statement
            .query_map([], read_source)
            .map_err(|_| anyhow!("source query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("source record invalid"));
        result
    }

    pub fn source(&self, id: &str) -> Result<Option<SourceRecord>> {
        self.connection()?
            .query_row(
                &format!("SELECT {SOURCE_COLUMNS}, encrypted_secret FROM sources WHERE id = ?1"),
                [id],
                |row| {
                    Ok(SourceRecord {
                        source: read_source(row)?,
                        encrypted_secret: row.get(ENCRYPTED_SECRET_INDEX)?,
                    })
                },
            )
            .optional()
            .map_err(|_| anyhow!("source query failed"))
    }

    /// Store exactly the encrypted secret supplied by the caller. `None` clears
    /// it; callers retaining a credential must pass its existing ciphertext.
    pub fn save_source(&self, source: Source, encrypted_secret: Option<String>) -> Result<Source> {
        self.save_source_with_verification(source, encrypted_secret, None)
    }

    pub fn save_source_with_verification(
        &self,
        mut source: Source,
        encrypted_secret: Option<String>,
        settings: Option<&gateway_domain::VerificationSettings>,
    ) -> Result<Source> {
        ensure!(!source.id.is_empty(), "source ID is required");
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("source transaction failed"))?;
        let settings = source_settings(&transaction, &source, settings)?;
        write_source(&transaction, &mut source, encrypted_secret)?;
        crate::verification::write_settings(&transaction, &source.id, &settings)?;
        transaction
            .commit()
            .map_err(|_| anyhow!("source commit failed"))?;
        Ok(source)
    }

    /// Replace only a matching source snapshot, preserving latest settings when omitted.
    pub fn save_source_if_current(
        &self,
        expected: &SourceRecord,
        source: Source,
        encrypted_secret: Option<String>,
    ) -> Result<Option<Source>> {
        self.save_source_with_verification_if_current(expected, source, encrypted_secret, None)
    }

    pub fn save_source_with_verification_if_current(
        &self,
        expected: &SourceRecord,
        mut source: Source,
        encrypted_secret: Option<String>,
        settings: Option<&gateway_domain::VerificationSettings>,
    ) -> Result<Option<Source>> {
        ensure!(source.id == expected.source.id, "source ID cannot change");
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("source transaction failed"))?;
        if matching_source(&transaction, expected)?.is_none() {
            return Ok(None);
        }
        let settings = source_settings(&transaction, &source, settings)?;
        write_source(&transaction, &mut source, encrypted_secret)?;
        crate::verification::write_settings(&transaction, &source.id, &settings)?;
        transaction
            .commit()
            .map_err(|_| anyhow!("source commit failed"))?;
        Ok(Some(source))
    }

    pub fn update_models_if_current(
        &self,
        expected: &SourceRecord,
        models: Vec<String>,
    ) -> Result<Option<Source>> {
        self.update_models_with_verification_if_current(expected, models)
    }

    /// Model discovery intersects the settings read inside this write transaction.
    pub fn update_models_with_verification_if_current(
        &self,
        expected: &SourceRecord,
        models: Vec<String>,
    ) -> Result<Option<Source>> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("source transaction failed"))?;
        let Some(current) = matching_source(&transaction, expected)? else {
            return Ok(None);
        };
        let mut source = current.source;
        source.models = models;
        source.updated_at = now_ms();
        let settings = source_settings(&transaction, &source, None)?;
        let models =
            serde_json::to_string(&source.models).map_err(|_| anyhow!("source models invalid"))?;
        transaction
            .execute(
                "UPDATE sources SET models = ?1, updated_at = ?2, models_synced_at = ?2 WHERE id = ?3",
                params![models, source.updated_at, source.id],
            )
            .map_err(|_| anyhow!("source models update failed"))?;
        crate::verification::write_settings(&transaction, &source.id, &settings)?;
        transaction
            .commit()
            .map_err(|_| anyhow!("source commit failed"))?;
        Ok(Some(source))
    }

    /// Do not publish a verification result for a source edited or deleted
    /// while its upstream check was in flight.
    pub fn set_source_status_if_current(
        &self,
        expected: &SourceRecord,
        status: &str,
        error: Option<&str>,
    ) -> Result<bool> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("source transaction failed"))?;
        if matching_source(&transaction, expected)?.is_none() {
            return Ok(false);
        }
        transaction
            .execute(
                "UPDATE sources SET status = ?1, last_error = ?2, updated_at = ?3 WHERE id = ?4",
                params![status, error, now_ms(), expected.source.id],
            )
            .map_err(|_| anyhow!("source status update failed"))?;
        transaction
            .commit()
            .map_err(|_| anyhow!("source commit failed"))?;
        Ok(true)
    }

    /// When the current list was last fetched from the platform; `None` means it
    /// came from the manifest or the operator, never from an upstream sync.
    pub fn source_models_synced_at(&self, id: &str) -> Result<Option<u64>> {
        self.connection()?
            .query_row(
                "SELECT models_synced_at FROM sources WHERE id = ?1",
                [id],
                |row| row.get::<_, Option<u64>>(0),
            )
            .optional()
            .map(|row| row.flatten())
            .map_err(|_| anyhow!("source catalogue status query failed"))
    }

    pub fn delete_source(&self, id: &str) -> Result<bool> {
        self.connection()?
            .execute("DELETE FROM sources WHERE id = ?1", [id])
            .map(|count| count != 0)
            .map_err(|_| anyhow!("source delete failed"))
    }

    pub fn set_source_status(
        &self,
        id: &str,
        status: &str,
        error_code: Option<&str>,
    ) -> Result<()> {
        let count = self
            .connection()?
            .execute(
                "UPDATE sources SET status = ?1, last_error = ?2, updated_at = ?3 WHERE id = ?4",
                params![status, error_code, now_ms(), id],
            )
            .map_err(|_| anyhow!("source status update failed"))?;
        ensure!(count != 0, "source not found");
        Ok(())
    }
}

fn source_settings(
    connection: &rusqlite::Connection,
    source: &Source,
    explicit: Option<&gateway_domain::VerificationSettings>,
) -> Result<gateway_domain::VerificationSettings> {
    let settings = if let Some(settings) = explicit {
        settings.clone()
    } else {
        let mut settings = crate::verification::read_settings(connection, &source.id)?;
        settings
            .models
            .retain(|model| source.models.contains(model));
        if settings.models.is_empty() || source.is_demo {
            settings.enabled = false;
        }
        settings
    };
    crate::verification::validate_settings(&settings, source)?;
    Ok(settings)
}

fn write_source(
    connection: &rusqlite::Connection,
    source: &mut Source,
    encrypted_secret: Option<String>,
) -> Result<()> {
    source.has_secret = encrypted_secret.is_some();
    let models =
        serde_json::to_string(&source.models).map_err(|_| anyhow!("source models invalid"))?;
    let auth_kind = match source.auth_kind {
        AuthKind::None => "none",
        AuthKind::Bearer => "bearer",
    };
    connection.execute(
        "INSERT INTO sources (id, name, base_url, auth_kind, enabled, allow_private, is_demo, models, encrypted_secret, status, last_error, updated_at, plugin_id, provider_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, base_url = excluded.base_url,
         auth_kind = excluded.auth_kind, enabled = excluded.enabled, allow_private = excluded.allow_private,
         is_demo = excluded.is_demo, models = excluded.models, encrypted_secret = excluded.encrypted_secret,
         status = excluded.status, last_error = excluded.last_error, updated_at = excluded.updated_at,
         plugin_id = excluded.plugin_id, provider_id = excluded.provider_id",
        params![source.id, source.name, source.base_url, auth_kind, source.enabled, source.allow_private,
            source.is_demo, models, encrypted_secret, source.status, source.last_error, source.updated_at, source.plugin_id, source.provider_id]
    ).map_err(|_| anyhow!("source save failed"))?;
    Ok(())
}

// Called only after BEGIN IMMEDIATE. Read once while other writers are excluded;
// never reacquire the Store mutex or compare only timestamps/has_secret flags.
fn matching_source(
    transaction: &rusqlite::Transaction<'_>,
    expected: &SourceRecord,
) -> Result<Option<SourceRecord>> {
    let current = transaction
        .query_row(
            &format!("SELECT {SOURCE_COLUMNS}, encrypted_secret FROM sources WHERE id = ?1"),
            [&expected.source.id],
            |row| {
                Ok(SourceRecord {
                    source: read_source(row)?,
                    encrypted_secret: row.get(ENCRYPTED_SECRET_INDEX)?,
                })
            },
        )
        .optional()
        .map_err(|_| anyhow!("source query failed"))?;
    let Some(current) = current else {
        return Ok(None);
    };
    let current_source =
        serde_json::to_value(&current.source).map_err(|_| anyhow!("source snapshot invalid"))?;
    let expected_source =
        serde_json::to_value(&expected.source).map_err(|_| anyhow!("source snapshot invalid"))?;
    if current.encrypted_secret != expected.encrypted_secret || current_source != expected_source {
        return Ok(None);
    }
    Ok(Some(current))
}

pub(crate) fn read_source(row: &Row<'_>) -> rusqlite::Result<Source> {
    let auth_kind: String = row.get(3)?;
    let models: String = row.get(7)?;
    Ok(Source {
        id: row.get(0)?,
        name: row.get(1)?,
        base_url: row.get(2)?,
        auth_kind: match auth_kind.as_str() {
            "none" => AuthKind::None,
            "bearer" => AuthKind::Bearer,
            _ => return Err(rusqlite::Error::InvalidQuery),
        },
        enabled: row.get(4)?,
        allow_private: row.get(5)?,
        is_demo: row.get(6)?,
        models: serde_json::from_str(&models).map_err(|_| rusqlite::Error::InvalidQuery)?,
        has_secret: row.get(8)?,
        status: row.get(9)?,
        last_error: row.get(10)?,
        updated_at: row.get(11)?,
        plugin_id: row.get(PLUGIN_ID_INDEX)?,
        provider_id: row.get(PROVIDER_ID_INDEX)?,
    })
}

impl Store {
    /// Request adjustments configured for one source, as raw JSON.
    ///
    /// Returned as `Value` rather than a typed rule so this crate does not depend
    /// on the control crate that defines the rule shape. An unreadable stored
    /// value yields `None`: a corrupt adjustment must not take a working source
    /// offline, so the caller treats it as "no rules".
    pub fn source_adjustments(&self, source_id: &str) -> Result<Option<serde_json::Value>> {
        let raw: Option<String> = self
            .connection()?
            .query_row(
                "SELECT rules FROM source_adjustments WHERE source_id = ?1",
                [source_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| anyhow!("source adjustment query failed"))?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(value) => Ok(Some(value)),
            Err(_) => {
                // Reported once per read and then ignored; the request proceeds
                // unmodified rather than failing.
                eprintln!("source_adjustments_unreadable source={source_id}");
                Ok(None)
            }
        }
    }

    /// Replace the adjustments of one source. An empty list removes the row.
    pub fn set_source_adjustments(&self, source_id: &str, rules: &serde_json::Value) -> Result<()> {
        let empty = rules.as_array().is_some_and(|list| list.is_empty());
        let connection = self.connection()?;
        if empty {
            connection
                .execute(
                    "DELETE FROM source_adjustments WHERE source_id = ?1",
                    [source_id],
                )
                .map_err(|_| anyhow!("source adjustment delete failed"))?;
            return Ok(());
        }
        connection
            .execute(
                "INSERT INTO source_adjustments (source_id, rules, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(source_id) DO UPDATE SET rules = excluded.rules,
                     updated_at = excluded.updated_at",
                params![
                    source_id,
                    serde_json::to_string(rules)
                        .map_err(|_| anyhow!("source adjustment encoding failed"))?,
                    now_ms(),
                ],
            )
            .map_err(|_| anyhow!("source adjustment save failed"))?;
        Ok(())
    }
}
