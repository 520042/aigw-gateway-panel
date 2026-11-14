use crate::Store;
use anyhow::{anyhow, Result};
use gateway_domain::now_ms;
use rusqlite::{params, OptionalExtension};

/// A stable alias an agent can call, pinned to exactly one upstream target.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModelRoute {
    pub alias: String,
    pub source_id: String,
    pub model: String,
    /// 0 = never called through this route; last call time otherwise.
    pub last_used_at: Option<u64>,
}

impl Store {
    pub fn model_routes(&self) -> Result<Vec<ModelRoute>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT alias, source_id, model, last_used_at FROM model_routes ORDER BY alias",
            )
            .map_err(|_| anyhow!("route query failed"))?;
        let rows = statement
            .query_map([], |row| {
                Ok(ModelRoute {
                    alias: row.get(0)?,
                    source_id: row.get(1)?,
                    model: row.get(2)?,
                    last_used_at: row.get(3)?,
                })
            })
            .map_err(|_| anyhow!("route query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route record invalid"))?;
        Ok(rows)
    }

    pub fn model_route(&self, alias: &str) -> Result<Option<ModelRoute>> {
        self.connection()?
            .query_row(
                "SELECT alias, source_id, model, last_used_at FROM model_routes WHERE alias = ?1",
                [alias],
                |row| {
                    Ok(ModelRoute {
                        alias: row.get(0)?,
                        source_id: row.get(1)?,
                        model: row.get(2)?,
                        last_used_at: row.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(|_| anyhow!("route query failed"))
    }

    /// Upsert one route. Aliases are unique by construction (primary key);
    /// editing a route is an explicit administrative decision.
    pub fn save_model_route(&self, alias: &str, source_id: &str, model: &str) -> Result<()> {
        let connection = self.connection()?;
        connection
            .execute(
                "INSERT INTO model_routes (alias, source_id, model, last_used_at)
                 VALUES (?1, ?2, ?3, NULL)
                 ON CONFLICT(alias) DO UPDATE SET source_id = excluded.source_id,
                     model = excluded.model",
                params![alias, source_id, model],
            )
            .map_err(|_| anyhow!("route save failed"))?;
        Ok(())
    }

    pub fn delete_model_route(&self, alias: &str) -> Result<bool> {
        let connection = self.connection()?;
        let deleted = connection
            .execute("DELETE FROM model_routes WHERE alias = ?1", [alias])
            .map_err(|_| anyhow!("route delete failed"))?;
        Ok(deleted != 0)
    }

    pub fn touch_model_route(&self, alias: &str) -> Result<()> {
        let connection = self.connection()?;
        connection
            .execute(
                "UPDATE model_routes SET last_used_at = ?1 WHERE alias = ?2",
                params![now_ms(), alias],
            )
            .map_err(|_| anyhow!("route touch failed"))?;
        Ok(())
    }
}
