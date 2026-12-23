//! Route groups: a name the client calls, resolved against an ordered list of
//! real targets.
//!
//! Distinct from model routes on purpose. An alias is pinned to one destination
//! and its chain only advances when an earlier target becomes *unavailable*; a
//! group is a bucket whose members are all plausible answers to the same name,
//! which is what `auto` and `free` mean.
use crate::Store;
use anyhow::{anyhow, Result};
use rusqlite::{params, OptionalExtension, Row};

/// One group with its ordered members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteGroup {
    pub name: String,
    pub description: Option<String>,
    /// How `members` is ordered for a call. `order` is the listed order, which
    /// is what every group did before strategies existed.
    pub strategy: String,
    /// `(source_id, model, weight)` in the order they will be tried.
    pub members: Vec<(String, String, u32)>,
    /// `(pattern, weight)` where a pattern is `<provider>/<model glob>`, with an
    /// optional `free:` prefix. Expanded at request time, so a model published
    /// later joins the group without an edit.
    pub patterns: Vec<(String, u32)>,
    /// `(group name, weight)` for a group held as a member of this one. Expanded
    /// when a request is planned, with a depth cap and a cycle check on save.
    pub nested: Vec<(String, u32)>,
    /// The one member a manual group sends every request to.
    pub picked: Option<(String, String)>,
    /// `off`, `session`, `turn` or `strict`: whether a conversation stays on
    /// the member that answered it (`turn` only within one turn).
    pub affinity: String,
    /// Connection ids this group may use. Empty means every connection.
    pub accounts: Vec<String>,
    /// Access key ids allowed to call this group. Empty means any key.
    pub keys: Vec<String>,
    /// Ordered turn rules, each with the members it sends a matching turn to.
    pub rules: Vec<GroupRule>,
    /// Switched off groups stay listed and keep their members, but a call that
    /// names one is refused instead of silently routing elsewhere.
    pub enabled: bool,
    /// Place in the console's list and in `/v1/models`, ascending.
    pub position: i64,
}

/// One turn rule: its conditions are ANDed; when it matches, `targets` go first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GroupRule {
    /// The turn's estimated length must be at least this. 0 means unset.
    pub min_tokens: u32,
    /// The turn must carry an image.
    pub images: bool,
    /// `on` (any reasoning) or a level the turn must reach (`low` … `max`).
    pub effort: Option<String>,
    /// Agent labels (lower case) the caller must match.
    pub agents: Vec<String>,
    /// `(source_id, model)` in the order they are tried first.
    pub targets: Vec<(String, String)>,
}

impl GroupRule {
    /// Whether the rule names any condition. A save refuses a rule with none:
    /// an always-on rule is a reordering that hides its own reason.
    pub fn has_condition(&self) -> bool {
        self.min_tokens > 0 || self.images || self.effort.is_some() || !self.agents.is_empty()
    }
}

/// The strategies a group may name. Unknown values are refused on write, so a
/// typo cannot silently fall back to `order` and look like it worked.
pub const STRATEGIES: &[&str] = &[
    "order",
    "rotate",
    "weighted",
    "expiring",
    "most_left",
    "cheap",
    "fast",
    "usage",
    "pace",
    "smart",
    "manual",
];

/// Weight bounds. 1 is the default and means "one turn per round"; the cap
/// matches magpie's, so a value copied from it means the same thing here.
pub const MIN_WEIGHT: u32 = 1;
pub const MAX_WEIGHT: u32 = 1000;

/// One group head row, before its members, patterns and rules are attached.
struct GroupHead {
    name: String,
    description: Option<String>,
    strategy: String,
    enabled: bool,
    position: i64,
    picked_source_id: Option<String>,
    picked_model: Option<String>,
    affinity: String,
}

fn read_group(row: &Row<'_>) -> rusqlite::Result<GroupHead> {
    Ok(GroupHead {
        name: row.get(0)?,
        description: row.get(1)?,
        strategy: row.get(2)?,
        enabled: row.get::<_, i64>(3)? != 0,
        position: row.get(4)?,
        picked_source_id: row.get(5)?,
        picked_model: row.get(6)?,
        affinity: row.get(7)?,
    })
}

impl Store {
    /// Every group in list order, with members attached.
    pub fn route_groups(&self) -> Result<Vec<RouteGroup>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT name, description, strategy, enabled, position,
                        picked_source_id, picked_model, affinity
                 FROM route_groups ORDER BY position, name",
            )
            .map_err(|_| anyhow!("route group query failed"))?;
        let heads = statement
            .query_map([], read_group)
            .map_err(|_| anyhow!("route group query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group record invalid"))?;
        let mut members = connection
            .prepare(
                "SELECT group_name, source_id, model, weight FROM route_group_members
                 ORDER BY group_name, position",
            )
            .map_err(|_| anyhow!("route group member query failed"))?;
        let all = members
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })
            .map_err(|_| anyhow!("route group member query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group member record invalid"))?;
        let mut groups: Vec<RouteGroup> = heads
            .into_iter()
            .map(|head| RouteGroup {
                name: head.name,
                description: head.description,
                strategy: head.strategy,
                members: Vec::new(),
                patterns: Vec::new(),
                nested: Vec::new(),
                picked: head.picked_source_id.zip(head.picked_model),
                affinity: head.affinity,
                accounts: Vec::new(),
                keys: Vec::new(),
                rules: Vec::new(),
                enabled: head.enabled,
                position: head.position,
            })
            .collect();
        for (group, source_id, model, weight) in all {
            if let Some(entry) = groups.iter_mut().find(|candidate| candidate.name == group) {
                entry.members.push((source_id, model, weight.max(0) as u32));
            }
        }
        let mut patterns = connection
            .prepare(
                "SELECT group_name, pattern, weight FROM route_group_patterns
                 ORDER BY group_name, position",
            )
            .map_err(|_| anyhow!("route group pattern query failed"))?;
        let all_patterns = patterns
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(|_| anyhow!("route group pattern query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group pattern record invalid"))?;
        for (group, pattern, weight) in all_patterns {
            if let Some(entry) = groups.iter_mut().find(|candidate| candidate.name == group) {
                entry.patterns.push((pattern, weight.max(0) as u32));
            }
        }
        let mut nested = connection
            .prepare(
                "SELECT group_name, nested, weight FROM route_group_nested
                 ORDER BY group_name, position",
            )
            .map_err(|_| anyhow!("route group nested query failed"))?;
        let all_nested = nested
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(|_| anyhow!("route group nested query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group nested record invalid"))?;
        for (group, nested_name, weight) in all_nested {
            if let Some(entry) = groups.iter_mut().find(|candidate| candidate.name == group) {
                entry.nested.push((nested_name, weight.max(0) as u32));
            }
        }
        let mut accounts = connection
            .prepare(
                "SELECT group_name, connection_id FROM route_group_accounts
                 ORDER BY group_name, position",
            )
            .map_err(|_| anyhow!("route group account query failed"))?;
        let all_accounts = accounts
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| anyhow!("route group account query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group account record invalid"))?;
        for (group, connection_id) in all_accounts {
            if let Some(entry) = groups.iter_mut().find(|candidate| candidate.name == group) {
                entry.accounts.push(connection_id);
            }
        }
        let mut keys = connection
            .prepare(
                "SELECT group_name, key_id FROM route_group_keys
                 ORDER BY group_name, position",
            )
            .map_err(|_| anyhow!("route group key query failed"))?;
        let all_keys = keys
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| anyhow!("route group key query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group key record invalid"))?;
        for (group, key_id) in all_keys {
            if let Some(entry) = groups.iter_mut().find(|candidate| candidate.name == group) {
                entry.keys.push(key_id);
            }
        }
        let mut targets = connection
            .prepare(
                "SELECT group_name, rule_position, source_id, model
                 FROM route_group_rule_targets
                 ORDER BY group_name, rule_position, position",
            )
            .map_err(|_| anyhow!("route group rule target query failed"))?;
        let mut by_rule: std::collections::HashMap<(String, i64), Vec<(String, String)>> =
            std::collections::HashMap::new();
        let all_targets = targets
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|_| anyhow!("route group rule target query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group rule target record invalid"))?;
        for (group, rule_position, source_id, model) in all_targets {
            by_rule
                .entry((group, rule_position))
                .or_default()
                .push((source_id, model));
        }
        let mut rules = connection
            .prepare(
                "SELECT group_name, position, min_tokens, images, effort, agents
                 FROM route_group_rules ORDER BY group_name, position",
            )
            .map_err(|_| anyhow!("route group rule query failed"))?;
        let all_rules = rules
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })
            .map_err(|_| anyhow!("route group rule query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group rule record invalid"))?;
        for (group, position, min_tokens, images, effort, agents) in all_rules {
            let rule = GroupRule {
                min_tokens: min_tokens.max(0) as u32,
                images: images != 0,
                effort: effort.filter(|value| !value.is_empty()),
                agents: agents
                    .split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .collect(),
                targets: by_rule
                    .remove(&(group.clone(), position))
                    .unwrap_or_default(),
            };
            if let Some(entry) = groups.iter_mut().find(|candidate| candidate.name == group) {
                entry.rules.push(rule);
            }
        }
        Ok(groups)
    }

    /// One group's nested group references, in order.
    pub fn route_group_nested(&self, name: &str) -> Result<Vec<(String, u32)>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT nested, weight FROM route_group_nested
                 WHERE group_name = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("route group nested query failed"))?;
        let rows = statement
            .query_map([name], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|_| anyhow!("route group nested query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group nested record invalid"))?;
        Ok(rows
            .into_iter()
            .map(|(nested, weight)| (nested, weight.max(0) as u32))
            .collect())
    }

    /// Replace a group's nested references. The referenced groups are validated
    /// by the caller (`groups::save`), which owns the cycle and depth rules; this
    /// only writes what it approved.
    pub fn save_route_group_nested(&self, name: &str, nested: &[(String, u32)]) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group nested transaction failed"))?;
        transaction
            .execute(
                "DELETE FROM route_group_nested WHERE group_name = ?1",
                [name],
            )
            .map_err(|_| anyhow!("route group nested delete failed"))?;
        let mut seen = std::collections::HashSet::new();
        let mut position = 0i64;
        for (nested_name, weight) in nested {
            if !seen.insert(nested_name.clone()) {
                continue;
            }
            transaction
                .execute(
                    "INSERT INTO route_group_nested (group_name, position, nested, weight)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        name,
                        position,
                        nested_name,
                        (*weight).clamp(MIN_WEIGHT, MAX_WEIGHT) as i64
                    ],
                )
                .map_err(|_| anyhow!("route group nested save failed"))?;
            position += 1;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group nested commit failed"))?;
        Ok(())
    }

    /// Drop references to a group that no longer exists. The trigger on
    /// `route_groups` cleans the rows a deleted group owns; this cleans the rows
    /// that *point at* it, so no outer group keeps a dangling name.
    pub fn remove_route_group_nested_refs(&self, name: &str) -> Result<()> {
        self.connection()?
            .execute("DELETE FROM route_group_nested WHERE nested = ?1", [name])
            .map_err(|_| anyhow!("route group nested cleanup failed"))?;
        Ok(())
    }

    /// One group's manual pick: the member every request goes to.
    pub fn route_group_pick(&self, name: &str) -> Result<Option<(String, String)>> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT picked_source_id, picked_model FROM route_groups WHERE name = ?1",
                [name],
                |row| {
                    Ok(row
                        .get::<_, Option<String>>(0)?
                        .zip(row.get::<_, Option<String>>(1)?))
                },
            )
            .optional()
            .map_err(|_| anyhow!("route group pick query failed"))
            .map(Option::flatten)
    }

    /// Set or clear the manual pick. The caller validates that the member is in
    /// the group; this only stores it.
    pub fn set_route_group_pick(&self, name: &str, picked: Option<(&str, &str)>) -> Result<()> {
        let (source_id, model) = match picked {
            Some((source_id, model)) => (Some(source_id), Some(model)),
            None => (None, None),
        };
        self.connection()?
            .execute(
                "UPDATE route_groups SET picked_source_id = ?2, picked_model = ?3 WHERE name = ?1",
                params![name, source_id, model],
            )
            .map_err(|_| anyhow!("route group pick save failed"))?;
        Ok(())
    }

    /// One group's affinity mode. `None` when the group does not exist.
    pub fn route_group_affinity(&self, name: &str) -> Result<Option<String>> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT affinity FROM route_groups WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| anyhow!("route group affinity query failed"))
    }

    pub fn set_route_group_affinity(&self, name: &str, affinity: &str) -> Result<()> {
        self.connection()?
            .execute(
                "UPDATE route_groups SET affinity = ?2 WHERE name = ?1",
                params![name, affinity],
            )
            .map_err(|_| anyhow!("route group affinity save failed"))?;
        Ok(())
    }

    pub fn route_group_accounts(&self, name: &str) -> Result<Vec<String>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT connection_id FROM route_group_accounts
                 WHERE group_name = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("route group account query failed"))?;
        let rows = statement
            .query_map([name], |row| row.get::<_, String>(0))
            .map_err(|_| anyhow!("route group account query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group account record invalid"))?;
        Ok(rows)
    }

    pub fn save_route_group_accounts(&self, name: &str, accounts: &[String]) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group account transaction failed"))?;
        transaction
            .execute(
                "DELETE FROM route_group_accounts WHERE group_name = ?1",
                [name],
            )
            .map_err(|_| anyhow!("route group account delete failed"))?;
        let mut seen = std::collections::HashSet::new();
        let mut position = 0i64;
        for connection_id in accounts {
            if !seen.insert(connection_id.clone()) {
                continue;
            }
            transaction
                .execute(
                    "INSERT INTO route_group_accounts (group_name, position, connection_id)
                     VALUES (?1, ?2, ?3)",
                    params![name, position, connection_id],
                )
                .map_err(|_| anyhow!("route group account save failed"))?;
            position += 1;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group account commit failed"))?;
        Ok(())
    }

    pub fn route_group_keys(&self, name: &str) -> Result<Vec<String>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT key_id FROM route_group_keys
                 WHERE group_name = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("route group key query failed"))?;
        let rows = statement
            .query_map([name], |row| row.get::<_, String>(0))
            .map_err(|_| anyhow!("route group key query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group key record invalid"))?;
        Ok(rows)
    }

    pub fn save_route_group_keys(&self, name: &str, keys: &[String]) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group key transaction failed"))?;
        transaction
            .execute("DELETE FROM route_group_keys WHERE group_name = ?1", [name])
            .map_err(|_| anyhow!("route group key delete failed"))?;
        let mut seen = std::collections::HashSet::new();
        let mut position = 0i64;
        for key_id in keys {
            if !seen.insert(key_id.clone()) {
                continue;
            }
            transaction
                .execute(
                    "INSERT INTO route_group_keys (group_name, position, key_id)
                     VALUES (?1, ?2, ?3)",
                    params![name, position, key_id],
                )
                .map_err(|_| anyhow!("route group key save failed"))?;
            position += 1;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group key commit failed"))?;
        Ok(())
    }

    pub fn route_group_rules(&self, name: &str) -> Result<Vec<GroupRule>> {
        let mut group = self
            .route_groups()?
            .into_iter()
            .find(|group| group.name == name);
        Ok(group.take().map(|group| group.rules).unwrap_or_default())
    }

    /// Replace a group's rules and their targets in one transaction.
    pub fn save_route_group_rules(&self, name: &str, rules: &[GroupRule]) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group rule transaction failed"))?;
        transaction
            .execute(
                "DELETE FROM route_group_rules WHERE group_name = ?1",
                [name],
            )
            .map_err(|_| anyhow!("route group rule delete failed"))?;
        transaction
            .execute(
                "DELETE FROM route_group_rule_targets WHERE group_name = ?1",
                [name],
            )
            .map_err(|_| anyhow!("route group rule target delete failed"))?;
        for (position, rule) in rules.iter().enumerate() {
            transaction
                .execute(
                    "INSERT INTO route_group_rules
                        (group_name, position, min_tokens, images, effort, agents)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        name,
                        position as i64,
                        i64::from(rule.min_tokens),
                        rule.images as i64,
                        rule.effort.as_deref(),
                        rule.agents.join(","),
                    ],
                )
                .map_err(|_| anyhow!("route group rule save failed"))?;
            let mut seen = std::collections::HashSet::new();
            let mut target_position = 0i64;
            for (source_id, model) in &rule.targets {
                if !seen.insert((source_id.clone(), model.clone())) {
                    continue;
                }
                transaction
                    .execute(
                        "INSERT INTO route_group_rule_targets
                            (group_name, rule_position, position, source_id, model)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![name, position as i64, target_position, source_id, model],
                    )
                    .map_err(|_| anyhow!("route group rule target save failed"))?;
                target_position += 1;
            }
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group rule commit failed"))?;
        Ok(())
    }

    /// The member a conversation is held to. The time is returned so the caller
    /// can decide whether the hold is still fresh.
    pub fn conversation_affinity(
        &self,
        group: &str,
        conversation: &str,
    ) -> Result<Option<(String, String, u64)>> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT source_id, model, updated_at FROM group_affinity
                 WHERE group_name = ?1 AND conversation = ?2",
                params![group, conversation],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?.max(0) as u64,
                    ))
                },
            )
            .optional()
            .map_err(|_| anyhow!("group affinity query failed"))
    }

    pub fn set_conversation_affinity(
        &self,
        group: &str,
        conversation: &str,
        source_id: &str,
        model: &str,
        at: u64,
    ) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO group_affinity
                    (group_name, conversation, source_id, model, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(group_name, conversation) DO UPDATE SET
                     source_id = excluded.source_id,
                     model = excluded.model,
                     updated_at = excluded.updated_at",
                params![group, conversation, source_id, model, at as i64],
            )
            .map_err(|_| anyhow!("group affinity save failed"))?;
        Ok(())
    }

    /// Drop holds nobody has used since `before`. Called on a write, so the
    /// table stays small without a background job.
    pub fn prune_conversation_affinity(&self, before: u64) -> Result<usize> {
        let removed = self
            .connection()?
            .execute(
                "DELETE FROM group_affinity WHERE updated_at < ?1",
                [before as i64],
            )
            .map_err(|_| anyhow!("group affinity prune failed"))?;
        Ok(removed)
    }

    /// One group's patterns, in order.
    pub fn route_group_patterns(&self, name: &str) -> Result<Vec<(String, u32)>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT pattern, weight FROM route_group_patterns
                 WHERE group_name = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("route group pattern query failed"))?;
        let rows = statement
            .query_map([name], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|_| anyhow!("route group pattern query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group pattern record invalid"))?;
        Ok(rows
            .into_iter()
            .map(|(pattern, weight)| (pattern, weight.max(0) as u32))
            .collect())
    }

    /// Replace a group's pattern list, in the same transaction shape as its
    /// members so the two never disagree about a group's shape.
    pub fn save_route_group_patterns(&self, name: &str, patterns: &[(String, u32)]) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group pattern transaction failed"))?;
        transaction
            .execute(
                "DELETE FROM route_group_patterns WHERE group_name = ?1",
                [name],
            )
            .map_err(|_| anyhow!("route group pattern delete failed"))?;
        let mut seen = std::collections::HashSet::new();
        let mut position = 0i64;
        for (pattern, weight) in patterns {
            if !seen.insert(pattern.clone()) {
                continue;
            }
            transaction
                .execute(
                    "INSERT INTO route_group_patterns (group_name, position, pattern, weight)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        name,
                        position,
                        pattern,
                        (*weight).clamp(MIN_WEIGHT, MAX_WEIGHT) as i64
                    ],
                )
                .map_err(|_| anyhow!("route group pattern save failed"))?;
            position += 1;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group pattern commit failed"))?;
        Ok(())
    }

    /// One group's strategy, or `None` when the group does not exist.
    pub fn route_group_strategy(&self, name: &str) -> Result<Option<String>> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT strategy FROM route_groups WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| anyhow!("route group strategy query failed"))
    }

    /// Whether one group is switched on. `None` when it does not exist.
    pub fn route_group_enabled(&self, name: &str) -> Result<Option<bool>> {
        let connection = self.connection()?;
        connection
            .query_row(
                "SELECT enabled FROM route_groups WHERE name = ?1",
                [name],
                |row| Ok(row.get::<_, i64>(0)? != 0),
            )
            .optional()
            .map_err(|_| anyhow!("route group enabled query failed"))
    }

    /// Switch one group on or off, keeping its members and place.
    pub fn set_route_group_enabled(&self, name: &str, enabled: bool) -> Result<bool> {
        let changed = self
            .connection()?
            .execute(
                "UPDATE route_groups SET enabled = ?2 WHERE name = ?1",
                params![name, enabled as i64],
            )
            .map_err(|_| anyhow!("route group enabled save failed"))?;
        Ok(changed > 0)
    }

    /// Move one group to a place in the list; everybody else keeps their order.
    pub fn set_route_group_position(&self, name: &str, position: i64) -> Result<bool> {
        let changed = self
            .connection()?
            .execute(
                "UPDATE route_groups SET position = ?2 WHERE name = ?1",
                params![name, position],
            )
            .map_err(|_| anyhow!("route group position save failed"))?;
        Ok(changed > 0)
    }

    /// The next free place after the last group, for a group being created.
    pub fn next_route_group_position(&self) -> Result<i64> {
        self.connection()?
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM route_groups",
                [],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("route group position query failed"))
    }

    /// Members of one group, in order. Empty when the group does not exist.
    pub fn route_group_members(&self, name: &str) -> Result<Vec<(String, String, u32)>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, model, weight FROM route_group_members
                 WHERE group_name = ?1 ORDER BY position",
            )
            .map_err(|_| anyhow!("route group member query failed"))?;
        let rows = statement
            .query_map([name], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(|_| anyhow!("route group member query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group member record invalid"))?;
        Ok(rows
            .into_iter()
            .map(|(source_id, model, weight)| (source_id, model, weight.max(0) as u32))
            .collect())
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
    /// gap-free sequence. `description` and `strategy` are left alone when
    /// `None`, which lets the console save members without having to echo them
    /// back — and, more importantly, lets the automatic `free` collection
    /// rewrite its members without resetting a strategy the operator chose.
    pub fn save_route_group(
        &self,
        name: &str,
        description: Option<&str>,
        strategy: Option<&str>,
        members: &[(String, String, u32)],
        created_at: u64,
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group transaction failed"))?;
        transaction
            .execute(
                "INSERT INTO route_groups (name, description, strategy, created_at, position)
                 VALUES (?1, ?2, COALESCE(?3, 'order'), ?4,
                         (SELECT COALESCE(MAX(position), -1) + 1 FROM route_groups))
                 ON CONFLICT(name) DO UPDATE SET
                     description = COALESCE(excluded.description, route_groups.description),
                     strategy = COALESCE(?3, route_groups.strategy)",
                params![name, description, strategy, created_at as i64],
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
        for (source_id, model, weight) in members {
            if !seen.insert((source_id.clone(), model.clone())) {
                continue;
            }
            let weight = (*weight).clamp(MIN_WEIGHT, MAX_WEIGHT);
            transaction
                .execute(
                    "INSERT INTO route_group_members (group_name, position, source_id, model, weight)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![name, position, source_id, model, weight as i64],
                )
                .map_err(|_| anyhow!("route group member save failed"))?;
            position += 1;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group commit failed"))?;
        Ok(())
    }

    /// Members the operator switched off without removing from the order.
    pub fn route_group_disabled_members(
        &self,
        name: &str,
    ) -> Result<std::collections::HashSet<(String, String)>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, model FROM route_group_disabled_members
                 WHERE group_name = ?1",
            )
            .map_err(|_| anyhow!("route group disabled query failed"))?;
        let rows = statement
            .query_map([name], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| anyhow!("route group disabled query failed"))?
            .collect::<rusqlite::Result<std::collections::HashSet<_>>>()
            .map_err(|_| anyhow!("route group disabled record invalid"))?;
        Ok(rows)
    }

    /// Replace the switched-off set for one group. A member not in the group's
    /// member list is ignored, so a stale pair cannot hide a later re-add.
    pub fn replace_route_group_disabled_members(
        &self,
        name: &str,
        disabled: &[(String, String)],
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group disabled transaction failed"))?;
        transaction
            .execute(
                "DELETE FROM route_group_disabled_members WHERE group_name = ?1",
                [name],
            )
            .map_err(|_| anyhow!("route group disabled delete failed"))?;
        for (source_id, model) in disabled {
            transaction
                .execute(
                    "INSERT OR IGNORE INTO route_group_disabled_members
                        (group_name, source_id, model) VALUES (?1, ?2, ?3)",
                    params![name, source_id, model],
                )
                .map_err(|_| anyhow!("route group disabled save failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group disabled commit failed"))?;
        Ok(())
    }

    /// Members sent in their vendor's fast mode (`fast` / `ultrafast`), keyed
    /// by `(source_id, model)`. Empty means every member is standard.
    pub fn route_group_member_tiers(
        &self,
        name: &str,
    ) -> Result<std::collections::HashMap<(String, String), String>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, model, tier FROM route_group_member_tiers
                 WHERE group_name = ?1",
            )
            .map_err(|_| anyhow!("route group tier query failed"))?;
        let rows = statement
            .query_map([name], |row| {
                Ok((
                    (row.get::<_, String>(0)?, row.get::<_, String>(1)?),
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|_| anyhow!("route group tier query failed"))?
            .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()
            .map_err(|_| anyhow!("route group tier record invalid"))?;
        Ok(rows)
    }

    /// Replace the fast-mode set for one group. A member not in the group's
    /// member list is ignored, like the disabled set; `standard` entries are
    /// simply left out by the caller.
    pub fn replace_route_group_member_tiers(
        &self,
        name: &str,
        tiers: &[((String, String), String)],
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group tier transaction failed"))?;
        transaction
            .execute(
                "DELETE FROM route_group_member_tiers WHERE group_name = ?1",
                [name],
            )
            .map_err(|_| anyhow!("route group tier delete failed"))?;
        for ((source_id, model), tier) in tiers {
            transaction
                .execute(
                    "INSERT OR IGNORE INTO route_group_member_tiers
                        (group_name, source_id, model, tier) VALUES (?1, ?2, ?3, ?4)",
                    params![name, source_id, model, tier],
                )
                .map_err(|_| anyhow!("route group tier save failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group tier commit failed"))?;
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

    /// Members the operator removed from an automatically collected group.
    ///
    /// A collected member is appended by `sync_free_group`; without this record
    /// the next sync treats it as eligible again and silently undoes the removal.
    pub fn route_group_exclusions(&self, group: &str) -> Result<Vec<(String, String)>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT source_id, model FROM route_group_exclusions
                 WHERE group_name = ?1 ORDER BY source_id, model",
            )
            .map_err(|_| anyhow!("route group exclusion query failed"))?;
        let rows = statement
            .query_map([group], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| anyhow!("route group exclusion query failed"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("route group exclusion record invalid"))?;
        Ok(rows)
    }

    /// Apply one save's exclusions in a single transaction.
    ///
    /// `added` are the members the operator explicitly restored, so their
    /// exclusion is cleared; `removed` are the members removed by hand, so they
    /// are recorded. Idempotent: a repeated save of the same list is a no-op.
    pub fn update_route_group_exclusions(
        &self,
        group: &str,
        added: &[(String, String)],
        removed: &[(String, String)],
        created_at: u64,
    ) -> Result<()> {
        if added.is_empty() && removed.is_empty() {
            return Ok(());
        }
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| anyhow!("route group exclusion transaction failed"))?;
        for (source_id, model) in added {
            transaction
                .execute(
                    "DELETE FROM route_group_exclusions
                     WHERE group_name = ?1 AND source_id = ?2 AND model = ?3",
                    params![group, source_id, model],
                )
                .map_err(|_| anyhow!("route group exclusion clear failed"))?;
        }
        for (source_id, model) in removed {
            transaction
                .execute(
                    "INSERT OR IGNORE INTO route_group_exclusions
                     (group_name, source_id, model, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![group, source_id, model, created_at as i64],
                )
                .map_err(|_| anyhow!("route group exclusion save failed"))?;
        }
        transaction
            .commit()
            .map_err(|_| anyhow!("route group exclusion commit failed"))?;
        Ok(())
    }

    /// Names that a group must not take: existing aliases and any model a
    /// configured Provider connection serves.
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
        let model: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM provider_connection_models WHERE model = ?1",
                [name],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("route model conflict query failed"))?;
        if model > 0 {
            return Ok(vec!["model"]);
        }
        Ok(Vec::new())
    }
}
