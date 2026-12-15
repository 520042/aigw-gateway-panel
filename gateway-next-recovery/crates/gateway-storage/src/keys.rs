use crate::Store;
use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use gateway_domain::{now_ms, AccessKey};
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const TOKEN_PREFIX: &str = "gwk_";
const TOKEN_LENGTH: usize = 47; // prefix + unpadded base64url of 32 random bytes
const HASH_DOMAIN: &[u8] = b"gateway/access-token/v1\0";

impl Store {
    pub fn keys(&self) -> Result<Vec<AccessKey>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT id, label, prefix, enabled, created_at FROM access_keys
                 ORDER BY created_at DESC, id",
            )
            .map_err(|_| anyhow!("access key query failed"))?;
        let result = statement
            .query_map([], read_key)
            .map_err(|_| anyhow!("access key query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("access key record invalid"));
        result
    }

    /// The token is returned here once. Only a domain-separated hash and a
    /// short display prefix are persisted; list/read APIs cannot recover it.
    pub fn create_key(&self, label: &str) -> Result<(AccessKey, String)> {
        let mut token = new_token()?;
        let mut id_bytes = [0u8; 16];
        OsRng
            .try_fill_bytes(&mut id_bytes)
            .map_err(|_| anyhow!("access key randomness unavailable"))?;
        let key = AccessKey {
            id: format!("key_{}", URL_SAFE_NO_PAD.encode(id_bytes)),
            label: label.to_owned(),
            prefix: token[..12].to_owned(),
            enabled: true,
            created_at: now_ms(),
        };
        let hash = token_hash(&token);
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("access key transaction failed"))?;
        transaction
            .execute(
                "INSERT INTO access_keys (id, label, prefix, enabled, created_at, token_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    key.id,
                    key.label,
                    key.prefix,
                    key.enabled,
                    key.created_at,
                    hash.as_slice()
                ],
            )
            .map_err(|_| anyhow!("access key create failed"))?;
        transaction
            .commit()
            .map_err(|_| anyhow!("access key commit failed"))?;
        Ok((key, std::mem::take(&mut *token)))
    }

    /// Rotation preserves ID, label, enabled state, and creation time. The old
    /// token is invalid as soon as the replacement hash transaction commits.
    pub fn rotate_key(&self, id: &str) -> Result<Option<(AccessKey, String)>> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("access key transaction failed"))?;
        let key = transaction
            .query_row(
                "SELECT id, label, prefix, enabled, created_at FROM access_keys WHERE id = ?1",
                [id],
                read_key,
            )
            .optional()
            .map_err(|_| anyhow!("access key query failed"))?;
        let Some(mut key) = key else {
            return Ok(None);
        };
        let mut token = new_token()?;
        key.prefix = token[..12].to_owned();
        let hash = token_hash(&token);
        transaction
            .execute(
                "UPDATE access_keys SET prefix = ?1, token_hash = ?2 WHERE id = ?3",
                params![key.prefix, hash.as_slice(), id],
            )
            .map_err(|_| anyhow!("access key rotation failed"))?;
        transaction
            .commit()
            .map_err(|_| anyhow!("access key commit failed"))?;
        Ok(Some((key, std::mem::take(&mut *token))))
    }

    pub fn set_key_enabled(&self, id: &str, enabled: bool) -> Result<bool> {
        self.connection()?
            .execute(
                "UPDATE access_keys SET enabled = ?1 WHERE id = ?2",
                params![enabled, id],
            )
            .map(|count| count != 0)
            .map_err(|_| anyhow!("access key update failed"))
    }

    pub fn delete_key(&self, id: &str) -> Result<bool> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("access key transaction failed"))?;
        let count = transaction
            .execute("DELETE FROM access_keys WHERE id = ?1", [id])
            .map_err(|_| anyhow!("access key delete failed"))?;
        // A group bound to this key would otherwise keep a name that can never
        // match a request, and the console would show a key that no longer exists.
        if count > 0 {
            transaction
                .execute("DELETE FROM route_group_keys WHERE key_id = ?1", [id])
                .map_err(|_| anyhow!("route group key cleanup failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("access key commit failed"))?;
        Ok(count != 0)
    }

    pub fn verify_key(&self, raw: &str) -> Result<bool> {
        if raw.len() != TOKEN_LENGTH || !raw.starts_with(TOKEN_PREFIX) {
            return Ok(false);
        }
        // Indexed lookup of the complete SHA-256 digest: never compare raw
        // tokens, iterate over stored tokens, or match only the display prefix.
        let hash = token_hash(raw);
        self.connection()?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM access_keys WHERE token_hash = ?1 AND enabled = 1)",
                [hash.as_slice()],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("access key verification failed"))
    }

    /// Resolve a client token to the id of the key that owns it.
    ///
    /// Returns `None` for an unknown or disabled token. The token itself is never
    /// stored or returned; callers only ever see the key id.
    pub fn key_id_for_token(&self, raw: &str) -> Result<Option<String>> {
        Ok(self.key_identity_for_token(raw)?.map(|(id, _)| id))
    }

    /// The id and the label of a client key, for hooks that are told which key a
    /// request came with (`ctx.key`). The token itself never leaves the store.
    pub fn key_identity_for_token(&self, raw: &str) -> Result<Option<(String, String)>> {
        if raw.len() != TOKEN_LENGTH || !raw.starts_with(TOKEN_PREFIX) {
            return Ok(None);
        }
        let hash = token_hash(raw);
        self.connection()?
            .query_row(
                "SELECT id, label FROM access_keys WHERE token_hash = ?1 AND enabled = 1",
                [hash.as_slice()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| anyhow!("access key verification failed"))
    }
}

fn new_token() -> Result<Zeroizing<String>> {
    let mut random = Zeroizing::new([0u8; 32]);
    OsRng
        .try_fill_bytes(random.as_mut())
        .map_err(|_| anyhow!("access key randomness unavailable"))?;
    let mut token = Zeroizing::new(String::with_capacity(TOKEN_LENGTH));
    token.push_str(TOKEN_PREFIX);
    URL_SAFE_NO_PAD.encode_string(random.as_ref(), &mut token);
    Ok(token)
}

fn token_hash(raw: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(HASH_DOMAIN);
    hasher.update(raw.as_bytes());
    hasher.finalize().into()
}

fn read_key(row: &Row<'_>) -> rusqlite::Result<AccessKey> {
    Ok(AccessKey {
        id: row.get(0)?,
        label: row.get(1)?,
        prefix: row.get(2)?,
        enabled: row.get(3)?,
        created_at: row.get(4)?,
    })
}
