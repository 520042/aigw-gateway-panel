//! Route groups: a name the client calls, resolved against an ordered list of
//! real targets.
//!
//! Distinct from model routes on purpose. An alias is pinned to one destination
//! and its chain only advances when an earlier target becomes *unavailable*; a
//! group is a bucket whose members are all plausible answers to the same name,
//! which is what `auto` and `free` mean.
use crate::Store;
use anyhow::{anyhow, Result};
use rusqlite::{params, Row};

/// One group with its ordered members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteGroup {
    pub name: String,
    pub description: Option<String>,
    /// `(source_id, model)` in the order they will be tried.
    pub members: Vec<(String, String)>,
}

fn read_group(row: &Row<'_>) -> rusqlite::Result<(String, Option<String>)> {
    Ok((row.get(0)?, row.get(1)?))
}

impl Store {
    /// Every group, name-ordered, with members attached.
    pub fn route_groups(&self) -> Result<Vec<RouteGroup>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare("SELECT name, description FROM route_groups ORDER BY name")
            .map_err(|_| anyhow!("route group query failed"))?;
        let heads = statement
            .query_map([], read_group)
            .map_err(|_| anyhow!("route group query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group record invalid"))?;
        let mut members = connection
            .prepare(
                "SELECT group_name, source_id, model FROM route_group_members
                 ORDER BY group_name, position",
            )
            .map_err(|_| anyhow!("route group member query failed"))?;
        let all = members
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|_| anyhow!("route group member query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group member record invalid"))?;
        let mut groups: Vec<RouteGroup> = heads
            .into_iter()
            .map(|(name, description)| RouteGroup {
                name,
                description,
                members: Vec::new(),
            })
            .collect();
        for (group, source_id, model) in all {
            if let Some(entry) = groups.iter_mut().find(|candidate| candidate.name == group) {
                entry.members.push((source_id, model));
            }
        }
        Ok(groups)
    }

    /// Members of one group, in order. Empty when the group does not exist.
    pub fn route_group_members(&self, name: &str) -> Result<Vec<(String, String)>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, model FROM route_group_members
                 WHERE group_name = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("route group member query failed"))?;
        let rows = statement
            .query_map([name], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| anyhow!("route group member query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group member record invalid"))?;
        Ok(rows)
    }

    /// Whether a name is already used by a group.
    pub fn route_group_exists(&self, name: &str) -> Result<bool> {
        let connection = self.connection()?;
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM route_groups WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("route group lookup failed"))?;
        Ok(count > 0)
    }

    /// Replace a group's member list.
    ///
    /// The whole list is rewritten in one transaction, so positions stay a
    /// gap-free sequence. `description` is left alone when `None`, which lets the
    /// console save members without having to echo the description back.
    pub fn save_route_group(
        &self,
        name: &str,
        description: Option<&str>,
        members: &[(String, String)],
        created_at: u64,
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group transaction failed"))?;
        transaction
            .execute(
                "INSERT INTO route_groups (name, description, created_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(name) DO UPDATE SET
                     description = COALESCE(excluded.description, route_groups.description)",
                params![name, description, created_at as i64],
            )
            .map_err(|_| anyhow!("route group save failed"))?;
        transaction
            .execute(
                "DELETE FROM route_group_members WHERE group_name = ?1",
                [name],
            )
            .map_err(|_| anyhow!("route group member delete failed"))?;
        // De-duplicate: the same destination twice would make the second entry
        // unreachable and the group's length misleading.
        let mut seen = std::collections::HashSet::new();
        let mut position = 0i64;
        for (source_id, model) in members {
            if !seen.insert((source_id.clone(), model.clone())) {
                continue;
            }
            transaction
                .execute(
                    "INSERT INTO route_group_members (group_name, position, source_id, model)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![name, position, source_id, model],
                )
                .map_err(|_| anyhow!("route group member save failed"))?;
            position += 1;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group commit failed"))?;
        Ok(())
    }

    /// Delete a group. Its members go with it via the trigger; the two seeded
    /// groups are recreated by the console rather than protected here, because a
    /// migration cannot know whether an operator meant to remove one.
    pub fn delete_route_group(&self, name: &str) -> Result<bool> {
        let connection = self.connection()?;
        let removed = connection
            .execute("DELETE FROM route_groups WHERE name = ?1", [name])
            .map_err(|_| anyhow!("route group delete failed"))?;
        Ok(removed > 0)
    }

    /// Names that a group must not take: existing aliases and any model a
    /// configured source serves.
    ///
    /// Checked at save time rather than at resolve time. A group that shadowed a
    /// model name would silently capture calls meant for that model, which is the
    /// kind of routing change nobody discovers until a client behaves differently.
    pub fn route_name_conflicts(&self, name: &str) -> Result<Vec<&'static str>> {
        let connection = self.connection()?;
        let alias: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM model_routes WHERE alias = ?1",
                [name],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("route alias conflict query failed"))?;
        if alias > 0 {
            return Ok(vec!["alias"]);
        }
        // The model lists are stored as a JSON array per source; `LIKE` on the
        // quoted form is exact enough because model ids cannot contain a quote.
        let model: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sources WHERE models LIKE ?1",
                [format!("%\"{name}\"%")],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("route model conflict query failed"))?;
        if model > 0 {
            return Ok(vec!["model"]);
        }
        Ok(Vec::new())
    }
}
