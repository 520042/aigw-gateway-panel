//! Operator-editable gateway settings.
//!
//! Values are plain strings and validated by the control layer before they are
//! written. An absent key means "fall back to the environment variable or the
//! built-in default", so an existing deployment is unchanged by migration 028.
use crate::Store;
use anyhow::{anyhow, Result};
use gateway_domain::now_ms;
use rusqlite::{params, OptionalExtension};

/// The persisted "国内镜像" switch. `"1"` = on, `"0"` = off, absent = off.
pub const MARKET_MIRROR: &str = "market.mirror";

impl Store {
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let value = self
            .connection()?
            .query_row(
                "SELECT value FROM gateway_settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| anyhow!("setting query failed"))?;
        Ok(value)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO gateway_settings (key, value, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET
                     value = excluded.value,
                     updated_at = excluded.updated_at",
                params![key, value, now_ms() as i64],
            )
            .map_err(|_| anyhow!("setting save failed"))?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<()> {
        self.connection()?
            .execute("DELETE FROM gateway_settings WHERE key = ?1", params![key])
            .map_err(|_| anyhow!("setting delete failed"))?;
        Ok(())
    }

    /// Whether the persisted market mirror switch is on. Absent/invalid = off.
    pub fn market_mirror(&self) -> Result<bool> {
        Ok(self
            .setting(MARKET_MIRROR)?
            .is_some_and(|value| value == "1"))
    }

    pub fn set_market_mirror(&self, on: bool) -> Result<()> {
        self.set_setting(MARKET_MIRROR, if on { "1" } else { "0" })
    }
}
