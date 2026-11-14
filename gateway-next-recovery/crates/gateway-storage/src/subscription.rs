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
            .prepare("SELECT source_id FROM source_subscription WHERE account_id = ?1 ORDER BY source_id")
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
                    (SELECT COUNT(*) FROM source_subscription m
                     JOIN sources s ON s.id = m.source_id AND s.enabled
                     WHERE m.account_id = subscription_accounts.id),
                    (SELECT COALESCE(GROUP_CONCAT(source_id), '') FROM source_subscription m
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
                        (SELECT COUNT(*) FROM source_subscription m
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
                "SELECT m.source_id FROM source_subscription m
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
                "DELETE FROM source_subscription WHERE account_id = ?1",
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
                        (SELECT COUNT(*) FROM source_subscription m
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
    pub fn set_source_subscription(&self, source_id: &str, account_id: Option<&str>) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("subscription link transaction failed"))?;
        transaction
            .execute(
                "DELETE FROM source_subscription WHERE source_id = ?1",
                [source_id],
            )
            .map_err(|_| anyhow!("subscription unlink failed"))?;
        if let Some(account_id) = account_id {
            transaction
                .execute(
                    "INSERT INTO source_subscription (source_id, account_id) VALUES (?1, ?2)",
                    params![source_id, account_id],
                )
                .map_err(|_| anyhow!("subscription link failed"))?;
            transaction
                .execute(
                    "UPDATE sources SET auth_kind = 'bearer' WHERE id = ?1",
                    params![source_id],
                )
                .map_err(|_| anyhow!("subscription auth update failed"))?;
        } else {
            transaction
                .execute(
                    "UPDATE sources SET auth_kind = 'none'
                     WHERE id = ?1 AND encrypted_secret IS NULL",
                    params![source_id],
                )
                .map_err(|_| anyhow!("subscription auth update failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("subscription link commit failed"))?;
        Ok(())
    }

    pub fn subscription_for_source(&self, source_id: &str) -> Result<Option<String>> {
        self.connection()?
            .query_row(
                "SELECT account_id FROM source_subscription WHERE source_id = ?1",
                [source_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| anyhow!("subscription link query failed"))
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
