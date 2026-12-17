use crate::Store;
use anyhow::{anyhow, Result};
use gateway_domain::{now_ms, SourceAccountView, SubscriptionAccount};
use rusqlite::{params, OptionalExtension};

// `encrypted_credential` is appended last so adding it did not renumber any
// column before it. These positions are shared with every query below.
pub(crate) const SUBSCRIPTION_COLUMNS: &str =
    "id, platform, name, status, expires_at, last_refresh_at, last_refresh_error, created_at, updated_at";
/// `encrypted_credential` in a query selecting `SUBSCRIPTION_COLUMNS, encrypted_credential`.
pub(crate) const SUBSCRIPTION_ENCRYPTED_INDEX: usize = 9;

impl Store {
    fn linked_ids(&self, connection: &rusqlite::Connection, id: &str) -> Result<Vec<String>> {
        let mut statement = connection
            .prepare(
                "SELECT id FROM provider_connections
                 WHERE credential_ref = ?1 AND enabled = 1 ORDER BY id",
            )
            .map_err(|_| anyhow!("subscription query failed"))?;
        let rows = statement
            .query_map([id], |row| row.get::<_, String>(0))
            .map_err(|_| anyhow!("subscription query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("subscription query failed"))?;
        Ok(rows)
    }

    pub fn subscription_accounts(&self) -> Result<Vec<SubscriptionAccount>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {SUBSCRIPTION_COLUMNS},
                    (SELECT COUNT(*) FROM provider_connections c
                     WHERE c.credential_ref = subscription_accounts.id AND c.enabled = 1),
                    (SELECT COALESCE(GROUP_CONCAT(id), '') FROM (
                        SELECT id FROM provider_connections
                        WHERE credential_ref = subscription_accounts.id AND enabled = 1
                        ORDER BY id))
                 FROM subscription_accounts ORDER BY created_at DESC, id"
            ))
            .map_err(|_| anyhow!("subscription query failed"))?;
        let rows = statement
            .query_map([], |row| {
                let mut account = read_account(row)?;
                account.linked_source_ids = row
                    .get::<_, String>(10)?
                    .split(',')
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
                    .collect();
                Ok(account)
            })
            .map_err(|_| anyhow!("subscription query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("subscription record invalid"))?;
        Ok(rows)
    }

    pub fn subscription_account(&self, id: &str) -> Result<Option<SubscriptionAccount>> {
        let connection = self.connection()?;
        let account = connection
            .query_row(
                &format!(
                    "SELECT {SUBSCRIPTION_COLUMNS},
                        (SELECT COUNT(*) FROM provider_connections c
                         WHERE c.credential_ref = subscription_accounts.id AND c.enabled = 1)
                     FROM subscription_accounts WHERE id = ?1"
                ),
                [id],
                read_account,
            )
            .optional()
            .map_err(|_| anyhow!("subscription query failed"))?;
        match account {
            Some(mut account) => {
                account.linked_source_ids = self.linked_ids(&connection, id)?;
                Ok(Some(account))
            }
            None => Ok(None),
        }
    }

    /// Store the account with its credential ciphertext in one transaction.
    pub fn create_subscription(
        &self,
        account: &SubscriptionAccount,
        encrypted_credential: String,
    ) -> Result<()> {
        let connection = self.connection()?;
        connection
            .execute(
                "INSERT INTO subscription_accounts (id, platform, name, status, expires_at,
                    last_refresh_at, last_refresh_error, encrypted_credential, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, ?6, ?7, ?8)",
                params![
                    account.id,
                    account.platform,
                    account.name,
                    account.status,
                    account.expires_at,
                    encrypted_credential,
                    account.created_at,
                    account.updated_at,
                ],
            )
            .map_err(|_| anyhow!("subscription save failed"))?;
        Ok(())
    }

    /// Replace an account's credential with a newly imported one, keeping the
    /// id so bound connections do not break. Status returns to `unknown`
    /// because imported material has not been proven by a request yet; the
    /// last-refresh timestamp is left alone (this was not a refresh).
    pub fn replace_subscription_credential(
        &self,
        id: &str,
        encrypted_credential: String,
        expires_at: Option<u64>,
    ) -> Result<bool> {
        let connection = self.connection()?;
        let changed = connection
            .execute(
                "UPDATE subscription_accounts SET encrypted_credential = ?1, expires_at = ?2,
                    status = 'unknown', last_refresh_error = NULL, updated_at = ?3
                 WHERE id = ?4",
                params![encrypted_credential, expires_at, now_ms(), id],
            )
            .map_err(|_| anyhow!("subscription import replace failed"))?;
        Ok(changed > 0)
    }

    /// Connections that would lose their credential if this account were deleted.
    ///
    /// G6: the binding moved from the legacy source pool to
    /// `provider_connections.credential_ref`; legacy `source_account` rows are
    /// retained as audit data and no longer block account management.
    pub fn subscription_linked_sources(&self, id: &str) -> Result<Vec<String>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT id FROM provider_connections
                 WHERE credential_ref = ?1 AND enabled = 1 ORDER BY id",
            )
            .map_err(|_| anyhow!("subscription query failed"))?;
        let rows = statement
            .query_map([id], |row| row.get::<_, String>(0))
            .map_err(|_| anyhow!("subscription query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("subscription query failed"))?;
        Ok(rows)
    }

    pub fn delete_subscription(&self, id: &str) -> Result<bool> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("subscription transaction failed"))?;
        transaction
            .execute(
                "UPDATE provider_connections SET credential_ref = NULL, revision = revision + 1
                 WHERE credential_ref = ?1",
                [id],
            )
            .map_err(|_| anyhow!("subscription connection unlink failed"))?;
        transaction
            .execute("DELETE FROM source_account WHERE account_id = ?1", [id])
            .map_err(|_| anyhow!("subscription unlink failed"))?;
        let deleted = transaction
            .execute("DELETE FROM subscription_accounts WHERE id = ?1", [id])
            .map_err(|_| anyhow!("subscription delete failed"))?;
        transaction
            .commit()
            .map_err(|_| anyhow!("subscription commit failed"))?;
        Ok(deleted != 0)
    }

    pub fn subscription_credential(
        &self,
        id: &str,
    ) -> Result<Option<(SubscriptionAccount, String)>> {
        let connection = self.connection()?;
        let pair = connection
            .query_row(
                &format!(
                    "SELECT {SUBSCRIPTION_COLUMNS}, encrypted_credential,
                        (SELECT COUNT(*) FROM provider_connections c
                         WHERE c.credential_ref = subscription_accounts.id AND c.enabled = 1)
                     FROM subscription_accounts WHERE id = ?1"
                ),
                [id],
                |row| {
                    Ok((
                        read_account_with_links(row, 10)?,
                        row.get(SUBSCRIPTION_ENCRYPTED_INDEX)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| anyhow!("subscription query failed"))?;
        match pair {
            Some((mut account, encrypted)) => {
                account.linked_source_ids = self.linked_ids(&connection, id)?;
                Ok(Some((account, encrypted)))
            }
            None => Ok(None),
        }
    }

    /// Atomically write the renewed credential and derived state. Both the
    /// singleflight winner and the callers it wakes observe one consistent row.
    pub fn save_subscription_renewal(
        &self,
        id: &str,
        encrypted_credential: String,
        expires_at: Option<u64>,
        status: &str,
        last_refresh_error: Option<&str>,
    ) -> Result<()> {
        let connection = self.connection()?;
        connection
            .execute(
                "UPDATE subscription_accounts SET encrypted_credential = ?1, expires_at = ?2,
                    status = ?3, last_refresh_at = ?4, last_refresh_error = ?5, updated_at = ?6
                 WHERE id = ?7",
                params![
                    encrypted_credential,
                    expires_at,
                    status,
                    now_ms(),
                    last_refresh_error,
                    now_ms(),
                    id,
                ],
            )
            .map_err(|_| anyhow!("subscription renewal failed"))?;
        Ok(())
    }

    /// Store a package's rotation only if the credential it used is still current.
    pub fn save_package_rotation(
        &self,
        id: &str,
        previous: &str,
        encrypted: &str,
        expires_at: Option<u64>,
    ) -> Result<bool> {
        let now = now_ms();
        let changed = self
            .connection()?
            .execute(
                "UPDATE subscription_accounts SET encrypted_credential = ?3, expires_at = ?4,
                status = 'active', last_refresh_at = ?5, last_refresh_error = NULL,
                updated_at = MAX(updated_at + 1, ?5)
             WHERE id = ?1 AND encrypted_credential = ?2",
                params![id, previous, encrypted, expires_at, now],
            )
            .map_err(|_| anyhow!("package rotation write failed"))?;
        Ok(changed == 1)
    }

    /// Record a refresh failure. Deliberately does NOT touch `updated_at`:
    /// the row version drives the single-flight "already renewed" check, and
    /// a failed attempt is not a renewal — waiters must still be able to try.
    pub fn set_subscription_status(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
    ) -> Result<()> {
        let connection = self.connection()?;
        connection
            .execute(
                "UPDATE subscription_accounts SET status = ?1, last_refresh_error = ?2
                 WHERE id = ?3",
                params![status, error, id],
            )
            .map_err(|_| anyhow!("subscription status update failed"))?;
        Ok(())
    }

    /// Link or unlink a subscription account, keeping the source's auth kind
    /// consistent: an account-backed source presents the account token as a
    /// Bearer credential, so linking forces `bearer`; unlinking reverts to
    /// `none` only when the source has no stored secret of its own.
    ///
    /// Replaces the source's whole account set with this one account. Use
    /// [`Self::set_source_accounts`] to configure a pool.
    pub fn set_source_subscription(&self, source_id: &str, account_id: Option<&str>) -> Result<()> {
        self.set_source_accounts(source_id, account_id.into_iter().collect())
    }

    /// Replace the ordered account pool of one source.
    ///
    /// Index 0 is tried first. An empty slice unlinks every account. Positions
    /// are stored explicitly so the operator's ordering survives a restart and
    /// "which account gets used first" is answerable without reading code.
    pub fn set_source_accounts(&self, source_id: &str, account_ids: Vec<&str>) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("subscription link transaction failed"))?;
        // A duplicate would violate the composite primary key and surface as an
        // opaque constraint error, so it is rejected with a clear message.
        let mut seen = std::collections::HashSet::new();
        for account_id in &account_ids {
            if !seen.insert(*account_id) {
                return Err(anyhow!("duplicate account in source pool"));
            }
        }
        transaction
            .execute(
                "DELETE FROM source_account WHERE source_id = ?1",
                [source_id],
            )
            .map_err(|_| anyhow!("subscription unlink failed"))?;
        for (position, account_id) in account_ids.iter().enumerate() {
            transaction
                .execute(
                    "INSERT INTO source_account (source_id, account_id, position, created_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![source_id, account_id, position as i64, now_ms()],
                )
                .map_err(|_| anyhow!("subscription link failed"))?;
        }
        if account_ids.is_empty() {
            transaction
                .execute(
                    "UPDATE sources SET auth_kind = 'none'
                     WHERE id = ?1 AND encrypted_secret IS NULL",
                    params![source_id],
                )
                .map_err(|_| anyhow!("subscription auth update failed"))?;
        } else {
            transaction
                .execute(
                    "UPDATE sources SET auth_kind = 'bearer' WHERE id = ?1",
                    params![source_id],
                )
                .map_err(|_| anyhow!("subscription auth update failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("subscription link commit failed"))?;
        Ok(())
    }

    /// Append one account to a source pool without rewriting the rest.
    ///
    /// A login used to read the pool, push the new id and write the whole list
    /// back. Two logins racing could each read the same list and the second write
    /// silently dropped the first account. `BEGIN IMMEDIATE` plus
    /// `INSERT OR IGNORE` makes the append a single serialized decision, and the
    /// position is allocated inside the same transaction. Returns whether a row
    /// was actually added (false when the account was already bound).
    pub fn append_source_account(&self, source_id: &str, account_id: &str) -> Result<bool> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("subscription append transaction failed"))?;
        let exists: i64 = transaction
            .query_row(
                "SELECT COUNT(*) FROM source_account WHERE source_id = ?1 AND account_id = ?2",
                params![source_id, account_id],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("subscription append query failed"))?;
        if exists > 0 {
            transaction
                .commit()
                .map_err(|_| anyhow!("subscription append commit failed"))?;
            return Ok(false);
        }
        let position: i64 = transaction
            .query_row(
                "SELECT COALESCE(MAX(position) + 1, 0) FROM source_account WHERE source_id = ?1",
                params![source_id],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("subscription append position failed"))?;
        transaction
            .execute(
                "INSERT INTO source_account (source_id, account_id, position, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![source_id, account_id, position, now_ms()],
            )
            .map_err(|_| anyhow!("subscription append failed"))?;
        // An account-backed source presents a bearer credential at call time.
        // A source with its own encrypted secret keeps its original auth kind.
        transaction
            .execute(
                "UPDATE sources SET auth_kind = 'bearer'
                 WHERE id = ?1 AND encrypted_secret IS NULL",
                params![source_id],
            )
            .map_err(|_| anyhow!("subscription auth update failed"))?;
        transaction
            .commit()
            .map_err(|_| anyhow!("subscription append commit failed"))?;
        Ok(true)
    }

    /// First account of a source in pool order. Kept for callers that only need
    /// "is this source account-backed, and by whom".
    pub fn subscription_for_source(&self, source_id: &str) -> Result<Option<String>> {
        Ok(self.source_accounts(source_id)?.into_iter().next())
    }

    /// The source's account ids in attempt order.
    pub fn source_accounts(&self, source_id: &str) -> Result<Vec<String>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT account_id FROM source_account
                 WHERE source_id = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("subscription pool query failed"))?;
        let rows = statement
            .query_map([source_id], |row| row.get::<_, String>(0))
            .map_err(|_| anyhow!("subscription pool query failed"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("subscription pool query failed"))
    }

    /// The source's pool in attempt order, with cooldown state for the console.
    pub fn source_account_views(&self, source_id: &str) -> Result<Vec<SourceAccountView>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT sa.account_id, a.name, a.platform, a.status, a.expires_at,
                        sa.cooldown_until, sa.cooldown_reason,
                        (SELECT NULLIF(COUNT(*), 0) FROM source_account_models m
                         WHERE m.source_id = sa.source_id AND m.account_id = sa.account_id)
                 FROM source_account sa
                 JOIN subscription_accounts a ON a.id = sa.account_id
                 WHERE sa.source_id = ?1 ORDER BY sa.position",
            )
            .map_err(|_| anyhow!("source account view query failed"))?;
        let rows = statement
            .query_map([source_id], |row| {
                Ok(SourceAccountView {
                    account_id: row.get(0)?,
                    name: row.get(1)?,
                    platform: row.get(2)?,
                    status: row.get(3)?,
                    expires_at: row.get(4)?,
                    cooldown_until: row.get(5)?,
                    cooldown_reason: row.get(6)?,
                    model_count: row.get::<_, Option<i64>>(7)?.map(|count| count as u64),
                })
            })
            .map_err(|_| anyhow!("source account view query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("source account view invalid"))?;
        Ok(rows)
    }

    /// Whether an account is cooling down for this source, and why.
    ///
    /// Cooldown is per (source, account): a rate limit for one model does not
    /// make the same account useless for another.
    pub fn account_cooling(
        &self,
        source_id: &str,
        account_id: &str,
    ) -> Result<Option<(u64, Option<String>)>> {
        let row: Option<(Option<i64>, Option<String>)> = self
            .connection()?
            .query_row(
                "SELECT cooldown_until, cooldown_reason FROM source_account
                 WHERE source_id = ?1 AND account_id = ?2",
                params![source_id, account_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| anyhow!("subscription cooldown query failed"))?;
        let Some((until, reason)) = row else {
            return Ok(None);
        };
        match until {
            // An expired cooldown reads as eligible. The row keeps its last
            // reason instead of being erased, so the console can still show why
            // it cooled down.
            Some(until) if until as u64 > now_ms() => Ok(Some((until as u64, reason))),
            _ => Ok(None),
        }
    }

    /// Put one account of a source into cooldown until `until_ms`.
    pub fn set_account_cooldown(
        &self,
        source_id: &str,
        account_id: &str,
        until_ms: u64,
        reason: &str,
    ) -> Result<()> {
        self.connection()?
            .execute(
                "UPDATE source_account SET cooldown_until = ?3, cooldown_reason = ?4
                 WHERE source_id = ?1 AND account_id = ?2",
                params![source_id, account_id, until_ms as i64, reason],
            )
            .map_err(|_| anyhow!("subscription cooldown update failed"))?;
        Ok(())
    }

    /// Clear a cooldown after a successful attempt.
    pub fn clear_account_cooldown(&self, source_id: &str, account_id: &str) -> Result<()> {
        self.connection()?
            .execute(
                "UPDATE source_account SET cooldown_until = NULL, cooldown_reason = NULL
                 WHERE source_id = ?1 AND account_id = ?2",
                params![source_id, account_id],
            )
            .map_err(|_| anyhow!("subscription cooldown clear failed"))?;
        Ok(())
    }
}

fn read_account(row: &rusqlite::Row<'_>) -> rusqlite::Result<SubscriptionAccount> {
    read_account_with_links(row, 9)
}

fn read_account_with_links(
    row: &rusqlite::Row<'_>,
    links_index: usize,
) -> rusqlite::Result<SubscriptionAccount> {
    Ok(SubscriptionAccount {
        id: row.get(0)?,
        platform: row.get(1)?,
        name: row.get(2)?,
        status: row.get(3)?,
        expires_at: row.get(4)?,
        last_refresh_at: row.get(5)?,
        last_refresh_error: row.get(6)?,
        linked_sources: row.get(links_index)?,
        // The id list is filled by the callers whose query selects it.
        linked_source_ids: Vec::new(),
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}
