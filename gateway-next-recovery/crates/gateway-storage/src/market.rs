//! The last valid community plugin registry, stored as opaque JSON.
//!
//! This is a cache, not an installation record. Keeping the raw payload means a
//! future registry field can be surfaced without a migration; the control layer
//! validates and shapes it, and nothing here executes plugin code.
use crate::Store;
use anyhow::{anyhow, Result};
use rusqlite::{params, OptionalExtension};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketCache {
    pub payload: String,
    pub source_url: String,
    pub fetched_at: u64,
}

impl Store {
    pub fn save_market_cache(
        &self,
        payload: &str,
        source_url: &str,
        fetched_at: u64,
    ) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO plugin_market_cache (id, payload, source_url, fetched_at)
                 VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET
                     payload = excluded.payload,
                     source_url = excluded.source_url,
                     fetched_at = excluded.fetched_at",
                params![payload, source_url, fetched_at as i64],
            )
            .map_err(|_| anyhow!("market cache save failed"))?;
        Ok(())
    }

    pub fn market_cache(&self) -> Result<Option<MarketCache>> {
        let row = self
            .connection()?
            .query_row(
                "SELECT payload, source_url, fetched_at FROM plugin_market_cache WHERE id = 1",
                [],
                |row| {
                    Ok(MarketCache {
                        payload: row.get(0)?,
                        source_url: row.get(1)?,
                        fetched_at: row.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(|_| anyhow!("market cache query failed"))?;
        Ok(row)
    }

    /// The tagged catalogue, on disk for the same reason the curated one is: a
    /// restart must not re-download 8 MB, and a slow read must still show the
    /// last valid copy. Same single-row shape as `plugin_market_cache`.
    pub fn save_tagged_cache(
        &self,
        payload: &str,
        source_url: &str,
        fetched_at: u64,
    ) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO plugin_tagged_cache (id, payload, source_url, fetched_at)
                 VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET
                     payload = excluded.payload,
                     source_url = excluded.source_url,
                     fetched_at = excluded.fetched_at",
                params![payload, source_url, fetched_at as i64],
            )
            .map_err(|_| anyhow!("tagged cache save failed"))?;
        Ok(())
    }

    pub fn tagged_cache(&self) -> Result<Option<MarketCache>> {
        let row = self
            .connection()?
            .query_row(
                "SELECT payload, source_url, fetched_at FROM plugin_tagged_cache WHERE id = 1",
                [],
                |row| {
                    Ok(MarketCache {
                        payload: row.get(0)?,
                        source_url: row.get(1)?,
                        fetched_at: row.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(|_| anyhow!("tagged cache query failed"))?;
        Ok(row)
    }
}
