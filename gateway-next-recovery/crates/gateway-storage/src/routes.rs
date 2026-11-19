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

    /// The ordered targets of one alias, including the primary one.
    ///
    /// Position 0 is the alias's own `model_routes` row; positions 1.. come from
    /// `model_route_targets`. A route with no extra targets returns one entry, so
    /// callers need no special case for "not a chain".
    pub fn model_route_chain(&self, alias: &str) -> Result<Vec<ModelRoute>> {
        let Some(primary) = self.model_route(alias)? else {
            return Ok(Vec::new());
        };
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, model FROM model_route_targets
                 WHERE alias = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("route chain query failed"))?;
        let extras = statement
            .query_map([alias], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| anyhow!("route chain query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route chain record invalid"))?;
        let mut chain = vec![primary.clone()];
        for (source_id, model) in extras {
            chain.push(ModelRoute {
                alias: primary.alias.clone(),
                source_id,
                model,
                last_used_at: primary.last_used_at,
            });
        }
        Ok(chain)
    }

    /// Every extra target, keyed by alias, in one query.
    ///
    /// The console lists all aliases at once; calling `model_route_chain` per
    /// alias would be one query per alias, which grows with the operator's
    /// configuration rather than with the request.
    pub fn model_route_extra_targets(
        &self,
    ) -> Result<std::collections::HashMap<String, Vec<(String, String)>>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT alias, source_id, model FROM model_route_targets
                 ORDER BY alias, position",
            )
            .map_err(|_| anyhow!("route chain query failed"))?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|_| anyhow!("route chain query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route chain record invalid"))?;
        let mut grouped: std::collections::HashMap<String, Vec<(String, String)>> =
            std::collections::HashMap::new();
        for (alias, source_id, model) in rows {
            grouped.entry(alias).or_default().push((source_id, model));
        }
        Ok(grouped)
    }

    /// Replace an alias's chain.
    ///
    /// `targets` is the full ordered list; the first element becomes the alias's
    /// primary target so every existing reader keeps working. An empty list
    /// deletes the route entirely.
    pub fn save_model_route_chain(&self, alias: &str, targets: &[(String, String)]) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("route chain transaction failed"))?;
        if targets.is_empty() {
            transaction
                .execute("DELETE FROM model_routes WHERE alias = ?1", [alias])
                .map_err(|_| anyhow!("route delete failed"))?;
            transaction
                .commit()
                .map_err(|_| anyhow!("route chain commit failed"))?;
            return Ok(());
        }
        let (source_id, model) = &targets[0];
        transaction
            .execute(
                "INSERT INTO model_routes (alias, source_id, model, last_used_at)
                 VALUES (?1, ?2, ?3, NULL)
                 ON CONFLICT(alias) DO UPDATE SET source_id = excluded.source_id,
                     model = excluded.model",
                params![alias, source_id, model],
            )
            .map_err(|_| anyhow!("route save failed"))?;
        transaction
            .execute("DELETE FROM model_route_targets WHERE alias = ?1", [alias])
            .map_err(|_| anyhow!("route chain delete failed"))?;
        for (position, (source_id, model)) in targets.iter().enumerate().skip(1) {
            transaction
                .execute(
                    "INSERT INTO model_route_targets (alias, position, source_id, model)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![alias, position as i64, source_id, model],
                )
                .map_err(|_| anyhow!("route chain save failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route chain commit failed"))?;
        Ok(())
    }
}
