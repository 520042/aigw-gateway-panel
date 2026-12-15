//! The price catalogue: models.dev reduced to money, keyed by provider and model.
//!
//! Magpie's rule is "the catalogue's own price first, models.dev otherwise". The
//! catalogue half lives on the connection's model rows (`cost_input` …); this
//! module is the second half.
//!
//! Two keys exist on purpose:
//!
//! * `(provider, model)` — the exact entry; a reseller may price the same model
//!   id differently from the vendor, and this is where that is kept;
//! * `('', model)` — written only when every provider that lists the id agrees
//!   on the price. It lets a connection whose provider is not in models.dev still
//!   be priced, without borrowing one vendor's price for another's model.
use crate::Store;
use anyhow::{anyhow, Result};
use gateway_domain::ModelCost;
use rusqlite::params;

/// One row of the reduced catalogue.
#[derive(Debug, Clone)]
pub struct PriceRow {
    pub provider: String,
    pub model: String,
    pub cost: ModelCost,
    /// The rates a request over 200k tokens is charged at, when the source
    /// prices one. `None` means one rate for every context length.
    pub over_200k: Option<ModelCost>,
    pub currency: String,
    pub source: String,
    pub fetched_at: u64,
}

/// A price as the store keeps it: the base rates and the long-context rates.
#[derive(Debug, Clone)]
pub struct Price {
    pub base: ModelCost,
    pub over_200k: Option<ModelCost>,
}

/// One catalogue entry, as the reference hands a plugin's `provider.models`.
#[derive(Debug, Clone)]
pub struct CatalogRow {
    pub provider: String,
    pub model: String,
    /// The provider's model object as JSON text (size-bounded on import).
    pub entry: String,
}

impl Store {
    /// Replace the whole catalogue snapshot in one transaction.
    pub fn replace_catalog_models(&self, rows: &[CatalogRow], fetched_at: u64) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("catalogue snapshot transaction failed"))?;
        transaction
            .execute("DELETE FROM catalog_models", [])
            .map_err(|_| anyhow!("catalogue snapshot replace failed"))?;
        for row in rows {
            transaction
                .execute(
                    "INSERT INTO catalog_models (provider, model, entry, fetched_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![row.provider, row.model, row.entry, fetched_at as i64],
                )
                .map_err(|_| anyhow!("catalogue row insert failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("catalogue snapshot commit failed"))
    }

    /// One provider's catalogue, keyed by model id. Empty means the feed does
    /// not know this provider, which is different from an empty provider.
    pub fn catalog_models(
        &self,
        provider: &str,
    ) -> Result<std::collections::HashMap<String, serde_json::Value>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare("SELECT model, entry FROM catalog_models WHERE provider = ?1")
            .map_err(|_| anyhow!("catalogue query failed"))?;
        let rows = statement
            .query_map([provider], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| anyhow!("catalogue query failed"))?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (model, entry) = row.map_err(|_| anyhow!("catalogue row invalid"))?;
            if let Ok(value) = serde_json::from_str(&entry) {
                out.insert(model, value);
            }
        }
        Ok(out)
    }
}

impl Store {
    /// Replace the whole snapshot in one transaction. A failed fetch never calls
    /// this, so the last good prices stay usable.
    pub fn replace_model_prices(&self, rows: &[PriceRow]) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("price snapshot transaction failed"))?;
        transaction
            .execute("DELETE FROM model_prices", [])
            .map_err(|_| anyhow!("price snapshot replace failed"))?;
        for row in rows {
            transaction
                .execute(
                    "INSERT INTO model_prices
                         (provider, model, input, output, cache_read, cache_write,
                          currency, source, fetched_at, over_200k)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        row.provider,
                        row.model,
                        row.cost.input,
                        row.cost.output,
                        row.cost.cache_read,
                        row.cost.cache_write,
                        row.currency,
                        row.source,
                        row.fetched_at as i64,
                        row.over_200k
                            .map(|cost| serde_json::to_string(&cost))
                            .transpose()
                            .map_err(|_| anyhow!("price over-200k encode failed"))?,
                    ],
                )
                .map_err(|_| anyhow!("price row insert failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("price snapshot commit failed"))
    }

    /// The price for one `(provider, model)`, exact entry first, then the
    /// provider-agnostic row.
    ///
    /// `None` means "no price known"; a zero-valued cost is a real price (a free
    /// model) and reads as `Some`.
    pub fn model_price(&self, provider: &str, model: &str) -> Result<Option<Price>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT input, output, cache_read, cache_write, over_200k
                 FROM model_prices
                 WHERE (provider = ?1 AND model = ?2) OR (provider = '' AND model = ?2)
                 ORDER BY CASE WHEN provider = ?1 THEN 0 ELSE 1 END
                 LIMIT 1",
            )
            .map_err(|_| anyhow!("price query failed"))?;
        let mut rows = statement
            .query(params![provider, model])
            .map_err(|_| anyhow!("price query failed"))?;
        let Some(row) = rows.next().map_err(|_| anyhow!("price query failed"))? else {
            return Ok(None);
        };
        let over: Option<String> = row.get(4).map_err(|_| anyhow!("price row invalid"))?;
        Ok(Some(Price {
            base: ModelCost {
                input: row.get(0).map_err(|_| anyhow!("price row invalid"))?,
                output: row.get(1).map_err(|_| anyhow!("price row invalid"))?,
                cache_read: row.get(2).map_err(|_| anyhow!("price row invalid"))?,
                cache_write: row.get(3).map_err(|_| anyhow!("price row invalid"))?,
            },
            over_200k: over.and_then(|text| serde_json::from_str::<ModelCost>(&text).ok()),
        }))
    }

    /// How much of the snapshot is loaded, for the console to state coverage.
    pub fn price_summary(&self) -> Result<PriceSummary> {
        let connection = self.connection()?;
        let (rows, fetched_at, source) = connection
            .query_row(
                "SELECT COUNT(*), COALESCE(MAX(fetched_at), 0),
                        COALESCE(MAX(source), '')
                 FROM model_prices",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)? as u64,
                        row.get::<_, i64>(1)? as u64,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .map_err(|_| anyhow!("price summary query failed"))?;
        Ok(PriceSummary {
            rows,
            fetched_at: (rows > 0).then_some(fetched_at),
            source: (rows > 0).then_some(source),
        })
    }
}

#[derive(Debug, Clone)]
pub struct PriceSummary {
    pub rows: u64,
    pub fetched_at: Option<u64>,
    pub source: Option<String>,
}
