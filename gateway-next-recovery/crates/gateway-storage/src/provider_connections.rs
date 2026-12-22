//! Configured Provider connections (G1).
//!
//! A row pins one implementation to one site and account reference. It does not
//! route anything yet: G2 consumes these rows. `credential_ref` is an opaque
//! Vault reference; no credential bytes or hashes are stored here.
use crate::Store;
use anyhow::{anyhow, Result};
use gateway_domain::ProviderConnection;
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};

const COLUMNS: &str = "id, provider_id, display_name, site, implementation_kind,
    implementation_id, package_name, package_version, package_sha256,
    execution_fingerprint, base_url, auth_kind, credential_ref, capabilities,
    enabled, status, last_error, revision, created_at, updated_at, allow_private,
    checkin_enabled";

impl Store {
    pub fn create_provider_connection(
        &self,
        connection: &ProviderConnection,
        encrypted_secret: Option<&str>,
    ) -> Result<()> {
        let capabilities = serde_json::to_string(&connection.capabilities)
            .map_err(|_| anyhow!("provider connection capabilities invalid"))?;
        self.connection()?
            .execute(
                "INSERT INTO provider_connections
                     (id, provider_id, display_name, site, implementation_kind,
                      implementation_id, package_name, package_version, package_sha256,
                      execution_fingerprint, base_url, auth_kind, credential_ref,
                      capabilities, enabled, status, last_error, revision, created_at, updated_at,
                      encrypted_secret, allow_private, checkin_enabled)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
                params![
                    connection.id,
                    connection.provider_id,
                    connection.display_name,
                    connection.site,
                    connection.implementation_kind,
                    connection.implementation_id,
                    connection.package_name,
                    connection.package_version,
                    connection.package_sha256,
                    connection.execution_fingerprint,
                    connection.base_url,
                    connection.auth_kind,
                    connection.credential_ref,
                    capabilities,
                    connection.enabled as i64,
                    connection.status,
                    connection.last_error,
                    connection.revision,
                    connection.created_at as i64,
                    connection.updated_at as i64,
                    encrypted_secret,
                    connection.allow_private as i64,
                    connection.checkin_enabled as i64,
                ],
            )
            .map_err(|_| anyhow!("provider connection insert failed"))?;
        Ok(())
    }

    pub fn provider_connections(&self) -> Result<Vec<ProviderConnection>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {COLUMNS} FROM provider_connections ORDER BY provider_id, site, created_at"
            ))
            .map_err(|_| anyhow!("provider connection query failed"))?;
        let rows = statement
            .query_map([], row_to_connection)
            .map_err(|_| anyhow!("provider connection query failed"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("provider connection query failed"))
    }

    pub fn provider_connection(&self, id: &str) -> Result<Option<ProviderConnection>> {
        self.connection()?
            .query_row(
                &format!("SELECT {COLUMNS} FROM provider_connections WHERE id = ?1"),
                [id],
                row_to_connection,
            )
            .optional()
            .map_err(|_| anyhow!("provider connection query failed"))
    }

    /// Connections already registered for one Provider (any site). Used to
    /// reject a second, different implementation for the same Provider/site
    /// instead of silently preferring whichever was created last.
    pub fn provider_connections_for(&self, provider_id: &str) -> Result<Vec<ProviderConnection>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {COLUMNS} FROM provider_connections WHERE provider_id = ?1 ORDER BY created_at"
            ))
            .map_err(|_| anyhow!("provider connection query failed"))?;
        let rows = statement
            .query_map([provider_id], row_to_connection)
            .map_err(|_| anyhow!("provider connection query failed"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("provider connection query failed"))
    }

    /// Delete one connection by id. Returns false when the id does not exist.
    pub fn delete_provider_connection(&self, id: &str) -> Result<bool> {
        // The wire map describes a row that no longer exists; a later connection
        // reusing the id must not inherit it.
        let _ = self.connection()?.execute(
            "DELETE FROM package_model_wires WHERE connection_id = ?1",
            [id],
        );
        let changed = self
            .connection()?
            .execute("DELETE FROM provider_connections WHERE id = ?1", [id])
            .map_err(|_| anyhow!("provider connection delete failed"))?;
        Ok(changed > 0)
    }

    /// Every connection that holds a stored secret, as one set of ids.
    ///
    /// Routing asks "can this member serve" for every member of a group, and the
    /// per-member secret lookup made that three queries per member — 2000 members
    /// in a `free` group cost ~110 ms on every single request. The ciphertext is
    /// never returned: only whether a row has one.
    pub fn connections_with_secret(&self) -> Result<std::collections::HashSet<String>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT id FROM provider_connections
                 WHERE encrypted_secret IS NOT NULL AND length(encrypted_secret) > 0",
            )
            .map_err(|_| anyhow!("provider connection secret query failed"))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|_| anyhow!("provider connection secret query failed"))?;
        rows.collect::<rusqlite::Result<std::collections::HashSet<_>>>()
            .map_err(|_| anyhow!("provider connection secret query failed"))
    }

    /// Store the encrypted direct secret for a connection. The context is the
    /// connection id, so a ciphertext cannot be replayed as another connection's.
    pub fn set_provider_connection_secret(&self, id: &str, encrypted: &str) -> Result<bool> {
        let changed = self
            .connection()?
            .execute(
                "UPDATE provider_connections SET encrypted_secret = ?2, revision = revision + 1 WHERE id = ?1",
                params![id, encrypted],
            )
            .map_err(|_| anyhow!("provider connection secret update failed"))?;
        Ok(changed > 0)
    }

    pub fn provider_connection_secret(&self, id: &str) -> Result<Option<String>> {
        self.connection()?
            .query_row(
                "SELECT encrypted_secret FROM provider_connections WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| anyhow!("provider connection secret query failed"))
            .map(Option::flatten)
    }

    /// A failed sync records only its own diagnostic on the unchanged connection.
    pub fn record_catalogue_error(
        &self,
        id: &str,
        revision: i64,
        code: &str,
        now: u64,
    ) -> Result<()> {
        self.connection()?.execute(
            "UPDATE provider_connections SET last_error = ?3, updated_at = ?4
             WHERE id = ?1 AND revision = ?2",
            params![id, revision, code, now],
        )?;
        Ok(())
    }

    pub fn update_provider_connection_status(
        &self,
        id: &str,
        status: &str,
        last_error: Option<&str>,
        updated_at: u64,
    ) -> Result<bool> {
        let changed = self
            .connection()?
            .execute(
                "UPDATE provider_connections SET status = ?2, last_error = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, status, last_error, updated_at as i64],
            )
            .map_err(|_| anyhow!("provider connection status update failed"))?;
        Ok(changed > 0)
    }

    /// Replace the catalogue of one connection. A failed refresh never calls
    /// this, so the last-good rows stay.
    pub fn replace_provider_connection_models(
        &self,
        connection_id: &str,
        models: &[gateway_domain::ProviderConnectionModel],
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("connection catalogue transaction failed"))?;
        Self::write_catalogue(&transaction, connection_id, models)?;
        transaction
            .commit()
            .map_err(|_| anyhow!("connection catalogue commit failed"))
    }

    /// Commit the catalogue and wire map only for the configuration that fetched them.
    pub fn commit_provider_catalogue(
        &self,
        snapshot: &gateway_domain::ProviderConnection,
        models: &[gateway_domain::ProviderConnectionModel],
        wires: &[(String, String)],
        discovered_base_url: Option<&str>,
        now: u64,
    ) -> Result<bool> {
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE provider_connections SET
                status = CASE WHEN enabled = 1 THEN 'ready' ELSE 'disabled' END,
                last_error = NULL, updated_at = ?3,
                revision = revision + CASE WHEN ?4 IS NOT NULL AND (base_url IS NULL OR trim(base_url) = '') THEN 1 ELSE 0 END,
                base_url = CASE WHEN ?4 IS NOT NULL AND (base_url IS NULL OR trim(base_url) = '') THEN ?4 ELSE base_url END
             WHERE id = ?1 AND revision = ?2",
            params![snapshot.id, snapshot.revision, now, discovered_base_url],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        Self::write_catalogue(&tx, &snapshot.id, models)?;
        Self::write_wires(&tx, &snapshot.id, wires)?;
        tx.commit()?;
        Ok(true)
    }

    fn write_catalogue(
        transaction: &Transaction<'_>,
        connection_id: &str,
        models: &[gateway_domain::ProviderConnectionModel],
    ) -> Result<()> {
        transaction
            .execute(
                "DELETE FROM provider_connection_models WHERE connection_id = ?1",
                [connection_id],
            )
            .map_err(|_| anyhow!("connection catalogue replace failed"))?;
        for model in models {
            let modalities = serde_json::to_string(&model.modalities)
                .map_err(|_| anyhow!("connection model modalities invalid"))?;
            transaction
                .execute(
                    "INSERT INTO provider_connection_models
                         (connection_id, model, display_name, owned_by, context_window,
                          max_output_tokens, modalities, reasoning, free, rate, status,
                          fetched_at, first_seen_at, last_seen_at,
                          cost_input, cost_output, cost_cache_read, cost_cache_write)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                             ?15, ?16, ?17, ?18)",
                    params![
                        connection_id,
                        model.model,
                        model.display_name,
                        model.owned_by,
                        model.context_window.map(|value| value as i64),
                        model.max_output_tokens.map(|value| value as i64),
                        modalities,
                        model.reasoning as i64,
                        model.free as i64,
                        model.rate,
                        model.status,
                        model.fetched_at.map(|value| value as i64),
                        model.first_seen_at as i64,
                        model.last_seen_at as i64,
                        model.cost.map(|cost| cost.input),
                        model.cost.and_then(|cost| cost.output),
                        model.cost.and_then(|cost| cost.cache_read),
                        model.cost.and_then(|cost| cost.cache_write),
                    ],
                )
                .map_err(|_| anyhow!("connection model insert failed"))?;
        }
        Ok(())
    }

    /// Replace the per-model package wire map for one connection.
    ///
    /// Only wires that differ from the OpenAI-compatible default are stored. A
    /// missing row is deliberately the default: every package connection created
    /// before this table existed keeps working without a backfill.
    pub fn replace_package_model_wires(
        &self,
        connection_id: &str,
        wires: &[(String, String)],
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("package wire transaction failed"))?;
        Self::write_wires(&transaction, connection_id, wires)?;
        transaction
            .commit()
            .map_err(|_| anyhow!("package wire commit failed"))
    }

    fn write_wires(
        transaction: &Transaction<'_>,
        connection_id: &str,
        wires: &[(String, String)],
    ) -> Result<()> {
        transaction
            .execute(
                "DELETE FROM package_model_wires WHERE connection_id = ?1",
                [connection_id],
            )
            .map_err(|_| anyhow!("package wire replace failed"))?;
        for (model, wire) in wires {
            transaction
                .execute(
                    "INSERT INTO package_model_wires (connection_id, model, wire)
                     VALUES (?1, ?2, ?3)",
                    params![connection_id, model, wire],
                )
                .map_err(|_| anyhow!("package wire insert failed"))?;
        }
        Ok(())
    }

    /// The declared wire for one model, or `None` for the OpenAI-compatible
    /// default. Unknown model ids are `None`, never an error: a caller may pin a
    /// model the catalogue has not synced yet.
    pub fn package_model_wire(&self, connection_id: &str, model: &str) -> Result<Option<String>> {
        self.connection()?
            .query_row(
                "SELECT wire FROM package_model_wires
                 WHERE connection_id = ?1 AND model = ?2",
                params![connection_id, model],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| anyhow!("package wire query failed"))
    }

    pub fn provider_connection_models(
        &self,
        connection_id: &str,
    ) -> Result<Vec<gateway_domain::ProviderConnectionModel>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT model, display_name, owned_by, context_window, max_output_tokens,
                        modalities, reasoning, free, status, fetched_at, first_seen_at, last_seen_at, rate,
                        cost_input, cost_output, cost_cache_read, cost_cache_write
                 FROM provider_connection_models WHERE connection_id = ?1 ORDER BY model",
            )
            .map_err(|_| anyhow!("connection model query failed"))?;
        let rows = statement
            .query_map([connection_id], |row| {
                let modalities: String = row.get(5)?;
                Ok(gateway_domain::ProviderConnectionModel {
                    model: row.get(0)?,
                    display_name: row.get(1)?,
                    owned_by: row.get(2)?,
                    context_window: row.get::<_, Option<i64>>(3)?.map(|value| value as u64),
                    max_output_tokens: row.get::<_, Option<i64>>(4)?.map(|value| value as u64),
                    modalities: serde_json::from_str(&modalities).unwrap_or_default(),
                    reasoning: row.get::<_, i64>(6)? != 0,
                    free: row.get::<_, i64>(7)? != 0,
                    status: row.get(8)?,
                    fetched_at: row.get::<_, Option<i64>>(9)?.map(|value| value as u64),
                    first_seen_at: row.get::<_, i64>(10)? as u64,
                    last_seen_at: row.get::<_, i64>(11)? as u64,
                    rate: row.get::<_, f64>(12)?,
                    cost: read_cost(row, 13)?,
                })
            })
            .map_err(|_| anyhow!("connection model query failed"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("connection model query failed"))
    }

    /// Every connection's catalogue, in one query.
    ///
    /// Group resolution and the ambiguity scan both need "does this connection
    /// serve this model" for every connection. Asking per connection turned one
    /// client call into two queries per configured upstream; on a machine with
    /// dozens of connections that is the dominant cost of a routing miss.
    /// The widest context window any connection advertises for each model name.
    ///
    /// The same model can sit on several connections with different limits; the
    /// insights page groups by model name, so it reports the widest one and the
    /// ratio it shows is therefore a lower bound on how full a call was.
    pub fn model_context_windows(&self) -> Result<std::collections::HashMap<String, u64>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT model, MAX(context_window)
                 FROM provider_connection_models
                 WHERE context_window IS NOT NULL AND context_window > 0
                 GROUP BY model",
            )
            .map_err(|_| anyhow!("connection model query failed"))?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
            })
            .map_err(|_| anyhow!("connection model query failed"))?;
        let mut windows = std::collections::HashMap::new();
        for row in rows {
            let (model, window) = row.map_err(|_| anyhow!("connection model query failed"))?;
            windows.insert(model, window);
        }
        Ok(windows)
    }

    pub fn provider_connection_models_all(
        &self,
    ) -> Result<std::collections::HashMap<String, Vec<gateway_domain::ProviderConnectionModel>>>
    {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT connection_id, model, display_name, owned_by, context_window,
                        max_output_tokens, modalities, reasoning, free, status,
                        fetched_at, first_seen_at, last_seen_at, rate,
                        cost_input, cost_output, cost_cache_read, cost_cache_write
                 FROM provider_connection_models ORDER BY connection_id, model",
            )
            .map_err(|_| anyhow!("connection model query failed"))?;
        let rows = statement
            .query_map([], |row| {
                let modalities: String = row.get(6)?;
                Ok((
                    row.get::<_, String>(0)?,
                    gateway_domain::ProviderConnectionModel {
                        model: row.get(1)?,
                        display_name: row.get(2)?,
                        owned_by: row.get(3)?,
                        context_window: row.get::<_, Option<i64>>(4)?.map(|value| value as u64),
                        max_output_tokens: row.get::<_, Option<i64>>(5)?.map(|value| value as u64),
                        modalities: serde_json::from_str(&modalities).unwrap_or_default(),
                        reasoning: row.get::<_, i64>(7)? != 0,
                        free: row.get::<_, i64>(8)? != 0,
                        status: row.get(9)?,
                        fetched_at: row.get::<_, Option<i64>>(10)?.map(|value| value as u64),
                        first_seen_at: row.get::<_, i64>(11)? as u64,
                        last_seen_at: row.get::<_, i64>(12)? as u64,
                        rate: row.get::<_, f64>(13)?,
                        cost: read_cost(row, 14)?,
                    },
                ))
            })
            .map_err(|_| anyhow!("connection model query failed"))?;
        let mut grouped: std::collections::HashMap<
            String,
            Vec<gateway_domain::ProviderConnectionModel>,
        > = std::collections::HashMap::new();
        for row in rows {
            let (connection_id, model) =
                row.map_err(|_| anyhow!("connection model query failed"))?;
            grouped.entry(connection_id).or_default().push(model);
        }
        Ok(grouped)
    }

    /// Apply an explicit approval/configuration change. Only the fields the
    /// operator owns are written; the implementation identity is immutable.
    #[allow(clippy::too_many_arguments)]
    pub fn update_provider_connection(
        &self,
        id: &str,
        capabilities: &[String],
        capability_changed: bool,
        credential_ref: Option<&str>,
        base_url: Option<&str>,
        enabled: bool,
        status: &str,
        updated_at: u64,
    ) -> Result<bool> {
        let capabilities = serde_json::to_string(capabilities)
            .map_err(|_| anyhow!("provider connection capabilities invalid"))?;
        let changed = self
            .connection()?
            .execute(
                "UPDATE provider_connections SET
                     capabilities = CASE WHEN ?2 THEN ?3 ELSE capabilities END,
                     credential_ref = CASE WHEN ?4 THEN ?5 ELSE credential_ref END,
                     base_url = CASE WHEN ?6 THEN ?7 ELSE base_url END,
                     enabled = ?8,
                     status = ?9,
                     revision = revision + 1,
                     updated_at = ?10
                 WHERE id = ?1",
                params![
                    id,
                    capability_changed as i64,
                    capabilities,
                    credential_ref.is_some() as i64,
                    credential_ref,
                    base_url.is_some() as i64,
                    base_url,
                    enabled as i64,
                    status,
                    updated_at as i64,
                ],
            )
            .map_err(|_| anyhow!("provider connection update failed"))?;
        Ok(changed > 0)
    }

    /// Complete a login only if the selected connection is unchanged since it started.
    pub fn bind_provider_connection_login(
        &self,
        id: &str,
        revision: i64,
        account_id: &str,
        updated_at: u64,
    ) -> Result<bool> {
        let changed = self
            .connection()?
            .execute(
                "UPDATE provider_connections SET credential_ref = ?3,
                status = CASE WHEN enabled = 1 THEN 'ready' ELSE 'disabled' END,
                last_error = NULL, revision = revision + 1, updated_at = ?4
             WHERE id = ?1 AND revision = ?2",
                params![id, revision, account_id, updated_at],
            )
            .map_err(|_| anyhow!("provider connection login binding failed"))?;
        Ok(changed > 0)
    }

    /// Set the credential kind without touching any other field. A key pasted
    /// into an existing connection changes this from `none` to `api_key`.
    pub fn set_provider_connection_auth_kind(
        &self,
        id: &str,
        auth_kind: &str,
        updated_at: u64,
    ) -> Result<bool> {
        let changed = self
            .connection()?
            .execute(
                "UPDATE provider_connections SET auth_kind = ?2, revision = revision + 1,
                    updated_at = ?3 WHERE id = ?1",
                params![id, auth_kind, updated_at as i64],
            )
            .map_err(|_| anyhow!("provider connection auth kind update failed"))?;
        Ok(changed > 0)
    }

    /// Toggle the automatic check-in switch without touching any other field.
    pub fn set_provider_connection_checkin(
        &self,
        id: &str,
        enabled: bool,
        updated_at: u64,
    ) -> Result<bool> {
        let changed = self
            .connection()?
            .execute(
                "UPDATE provider_connections SET checkin_enabled = ?2, updated_at = ?3
                 WHERE id = ?1",
                params![id, enabled as i64, updated_at as i64],
            )
            .map_err(|_| anyhow!("provider connection check-in update failed"))?;
        Ok(changed > 0)
    }

    /// Pin a package connection to its current version, or release the pin so
    /// it follows the package's active version again. Returns false when the
    /// connection does not exist; an unrelated connection accepts the call as a
    /// no-op (the pin only matters for package connections).
    pub fn set_provider_connection_package_pin(
        &self,
        id: &str,
        pinned: bool,
        now: u64,
    ) -> Result<bool> {
        let connection = self.connection()?;
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM provider_connections WHERE id = ?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("provider connection pin lookup failed"))?;
        if !exists {
            return Ok(false);
        }
        if pinned {
            connection
                .execute(
                    "INSERT INTO provider_connection_package_pins (connection_id, pinned_at)
                     VALUES (?1, ?2)
                     ON CONFLICT(connection_id) DO UPDATE SET pinned_at = excluded.pinned_at",
                    params![id, now as i64],
                )
                .map_err(|_| anyhow!("provider connection pin failed"))?;
        } else {
            connection
                .execute(
                    "DELETE FROM provider_connection_package_pins WHERE connection_id = ?1",
                    [id],
                )
                .map_err(|_| anyhow!("provider connection pin clear failed"))?;
        }
        Ok(true)
    }

    /// Whether a connection is explicitly pinned to its package version.
    pub fn provider_connection_package_pinned(&self, id: &str) -> Result<bool> {
        let pinned: bool = self
            .connection()?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM provider_connection_package_pins WHERE connection_id = ?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("provider connection pin query failed"))?;
        Ok(pinned)
    }
}

fn row_to_connection(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProviderConnection> {
    let capabilities: String = row.get(13)?;
    Ok(ProviderConnection {
        id: row.get(0)?,
        provider_id: row.get(1)?,
        display_name: row.get(2)?,
        site: row.get(3)?,
        implementation_kind: row.get(4)?,
        implementation_id: row.get(5)?,
        package_name: row.get(6)?,
        package_version: row.get(7)?,
        package_sha256: row.get(8)?,
        execution_fingerprint: row.get(9)?,
        base_url: row.get(10)?,
        auth_kind: row.get(11)?,
        credential_ref: row.get(12)?,
        capabilities: serde_json::from_str(&capabilities).unwrap_or_default(),
        enabled: row.get::<_, i64>(14)? != 0,
        status: row.get(15)?,
        last_error: row.get(16)?,
        revision: row.get(17)?,
        created_at: row.get::<_, i64>(18)? as u64,
        updated_at: row.get::<_, i64>(19)? as u64,
        allow_private: row.get::<_, i64>(20)? != 0,
        checkin_enabled: row.get::<_, i64>(21)? != 0,
    })
}

/// Read the four price buckets, tolerating rows written before 036.
///
/// `input` is required to make a price usable: without it the other three cannot
/// be turned into money. A missing `input` therefore reads as "no price", not as
/// a zero-valued one.
fn read_cost(
    row: &rusqlite::Row<'_>,
    at: usize,
) -> rusqlite::Result<Option<gateway_domain::ModelCost>> {
    let input: Option<f64> = row.get(at)?;
    let Some(input) = input else {
        return Ok(None);
    };
    Ok(Some(gateway_domain::ModelCost {
        input,
        output: row.get(at + 1)?,
        cache_read: row.get(at + 2)?,
        cache_write: row.get(at + 3)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// The wire map is replaced with the catalogue, and an absent row is the
    /// OpenAI-compatible default rather than an error.
    #[test]
    fn package_wires_round_trip_and_follow_the_catalogue() -> Result<()> {
        let dir = tempdir()?;
        let store = Store::open(&dir.path().join("gateway.db"))?;
        store.replace_package_model_wires(
            "pc_a",
            &[("messages-model".into(), "anthropic".into())],
        )?;
        assert_eq!(
            store
                .package_model_wire("pc_a", "messages-model")?
                .as_deref(),
            Some("anthropic")
        );
        assert_eq!(store.package_model_wire("pc_a", "other")?, None);
        // A re-sync without the declaration clears the old row: the model must
        // not keep being called with a shape its package stopped asking for.
        store.replace_package_model_wires("pc_a", &[])?;
        assert_eq!(store.package_model_wire("pc_a", "messages-model")?, None);
        Ok(())
    }
}
