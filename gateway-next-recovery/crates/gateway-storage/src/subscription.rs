use crate::Store;
use anyhow::{anyhow, Result};
use gateway_domain::{now_ms, SubscriptionAccount};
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
            .prepare("SELECT source_id FROM source_account WHERE account_id = ?1 ORDER BY source_id")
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
                    (SELECT COUNT(*) FROM source_account m
                     JOIN sources s ON s.id = m.source_id AND s.enabled
                     WHERE m.account_id = subscription_accounts.id),
                    (SELECT COALESCE(GROUP_CONCAT(source_id), '') FROM source_account m
                     WHERE m.account_id = subscription_accounts.id)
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
                        (SELECT COUNT(*) FROM source_account m
                         JOIN sources s ON s.id = m.source_id AND s.enabled
                         WHERE m.account_id = subscription_accounts.id)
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

    /// Deleting an account that still backs enabled sources would silently
    /// break those sources' credentials, so the caller must check first.
    pub fn subscription_linked_sources(&self, id: &str) -> Result<Vec<String>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT m.source_id FROM source_account m
                 JOIN sources s ON s.id = m.source_id AND s.enabled WHERE m.account_id = ?1",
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
                "DELETE FROM source_account WHERE account_id = ?1",
                [id],
            )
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
                        (SELECT COUNT(*) FROM source_account m
                         JOIN sources s ON s.id = m.source_id AND s.enabled
                         WHERE m.account_id = subscription_accounts.id)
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
