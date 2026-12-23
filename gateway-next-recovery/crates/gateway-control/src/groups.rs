//! Managing route groups: a name clients call, backed by ordered targets.
use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// Same character rule as an alias: a group name is a model name to the client,
/// so it must survive being used as one.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && !name.contains('@')
        && name.chars().all(|c| !c.is_whitespace() && !c.is_control())
}

/// A parsed member pattern: `free:` prefix, provider id (`*` for any) and a
/// model glob. A pattern joins models published later, which is why it is
/// expanded when a request is planned instead of when the group is saved.
struct Pattern {
    free_only: bool,
    provider: String,
    glob: String,
}

fn parse_pattern(raw: &str) -> Option<Pattern> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 256 {
        return None;
    }
    let (free_only, rest) = match raw.strip_prefix("free:") {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    let (provider, glob) = rest.split_once('/')?;
    let provider = provider.trim();
    let glob = glob.trim();
    if provider.is_empty()
        || glob.is_empty()
        || provider.contains('@')
        || glob.contains('@')
        || !provider
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '*'))
        || !glob.chars().all(|c| !c.is_whitespace() && !c.is_control())
    {
        return None;
    }
    Some(Pattern {
        free_only,
        provider: provider.to_owned(),
        glob: glob.to_owned(),
    })
}

/// `*` matches any run of characters, `?` exactly one. Anchored at both ends,
/// so `glm*` does not match `my-glm`.
fn glob_matches(pattern: &str, value: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let value: Vec<char> = value.chars().collect();
    // Linear backtracking matcher: no regex dependency, no pathological
    // compilation, and a hostile pattern cannot make it exponential.
    let (mut p, mut v) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while v < value.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == value[v]) {
            p += 1;
            v += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, v));
            p += 1;
        } else if let Some((star_p, star_v)) = star {
            p = star_p + 1;
            v = star_v + 1;
            star = Some((star_p, star_v + 1));
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// Every member a group's patterns match right now, in declaration order.
///
/// A pattern naming a provider this machine does not have matches nothing; that
/// is not an error, because a group exported from another machine legitimately
/// names providers this one lacks.
pub(crate) fn expand_patterns(
    state: &GatewayContext,
    patterns: &[(String, u32)],
) -> Result<Vec<(String, String, u32)>, ApiError> {
    if patterns.is_empty() {
        return Ok(Vec::new());
    }
    let mut connections = state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?;
    connections.sort_by(|left, right| left.display_name.cmp(&right.display_name));
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (raw, weight) in patterns {
        let Some(pattern) = parse_pattern(raw) else {
            continue;
        };
        for connection in &connections {
            if pattern.provider != "*" && connection.provider_id != pattern.provider {
                continue;
            }
            for model in state
                .store
                .provider_connection_models(&connection.id)
                .map_err(ApiError::storage)?
            {
                if model.status == "deprecated" {
                    continue;
                }
                if pattern.free_only && !model.free {
                    continue;
                }
                if !glob_matches(&pattern.glob, &model.model) {
                    continue;
                }
                if seen.insert((connection.id.clone(), model.model.clone())) {
                    out.push((connection.id.clone(), model.model, (*weight).max(1)));
                }
                if out.len() >= MAX_GROUP_MEMBERS * 64 {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

/// One group's strategy, its callable members (patterns and nested groups
/// expanded), and the controls a plan applies: manual pick, affinity, the
/// accounts it may use, the keys allowed to call it, and its turn rules.
pub(crate) struct GroupShape {
    pub(crate) strategy: String,
    pub(crate) members: Vec<(String, String, u32)>,
    pub(crate) pattern_declared: bool,
    pub(crate) picked: Option<(String, String)>,
    pub(crate) affinity: String,
    pub(crate) accounts: Vec<String>,
    pub(crate) keys: Vec<String>,
    pub(crate) rules: Vec<gateway_storage::groups::GroupRule>,
}

/// How many groups deep a nested chain may run. The reference project caps it at
/// eight; beyond that a group is a tangle nobody can read, and a cycle would
/// otherwise be reachable only at request time.
pub(crate) const MAX_GROUP_DEPTH: usize = 8;

/// Whether `root`'s nested references can reach `target`. Used before a save to
/// refuse a cycle: `a` holding `b` while `b` holds `a` has no first member, and
/// resolving that at request time would either hang or silently drop rows.
fn reaches_group(
    state: &GatewayContext,
    root: &str,
    target: &str,
    depth: usize,
    seen: &mut std::collections::HashSet<String>,
) -> Result<bool, ApiError> {
    if root == target {
        return Ok(true);
    }
    if depth >= MAX_GROUP_DEPTH || !seen.insert(root.to_owned()) {
        return Ok(false);
    }
    for (nested, _) in state
        .store
        .route_group_nested(root)
        .map_err(ApiError::storage)?
    {
        if reaches_group(state, &nested, target, depth + 1, seen)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Append one group's own members, patterns and nested groups to `out`.
///
/// A nested group contributes its own expanded members at the position of the
/// reference, keeping the outer group's order readable. The `stack` guards
/// against a cycle that was stored before this rule existed; a group already on
/// the stack contributes nothing rather than recursing forever.
fn collect_group_members(
    state: &GatewayContext,
    name: &str,
    depth: usize,
    stack: &mut Vec<String>,
    out: &mut Vec<(String, String, u32)>,
    seen: &mut std::collections::HashSet<(String, String)>,
) -> Result<(), ApiError> {
    if depth > MAX_GROUP_DEPTH || stack.iter().any(|entry| entry == name) {
        return Ok(());
    }
    stack.push(name.to_owned());
    // A member switched off belongs to the group that lists it, and a nested
    // group's own pauses must hold when it is reached through an outer group:
    // otherwise pausing a member in the inner group would silently do nothing.
    let paused = state
        .store
        .route_group_disabled_members(name)
        .map_err(ApiError::storage)?;
    for (source_id, model, weight) in state
        .store
        .route_group_members(name)
        .map_err(ApiError::storage)?
    {
        if paused.contains(&(source_id.clone(), model.clone())) {
            continue;
        }
        if seen.insert((source_id.clone(), model.clone())) {
            out.push((source_id, model, weight));
        }
    }
    for (source_id, model, weight) in expand_patterns(
        state,
        &state
            .store
            .route_group_patterns(name)
            .map_err(ApiError::storage)?,
    )? {
        if paused.contains(&(source_id.clone(), model.clone())) {
            continue;
        }
        if seen.insert((source_id.clone(), model.clone())) {
            out.push((source_id, model, weight));
        }
    }
    for (nested, weight) in state
        .store
        .route_group_nested(name)
        .map_err(ApiError::storage)?
    {
        // A switched-off group contributes nothing, the same way a call naming
        // it is refused: "off" must not leak its members into an outer group.
        if !state
            .store
            .route_group_enabled(&nested)
            .map_err(ApiError::storage)?
            .unwrap_or(false)
        {
            continue;
        }
        let before = out.len();
        collect_group_members(state, &nested, depth + 1, stack, out, seen)?;
        // The reference's weight scales what the nested group brings in; with one
        // member it is that member's weight, with several the whole block shares
        // it, which is how a weighted outer group sees a sub-pool.
        if weight != 1 {
            for entry in out.iter_mut().skip(before) {
                entry.2 = entry.2.saturating_mul(weight).clamp(1, 1000);
            }
        }
    }
    stack.pop();
    Ok(())
}

/// How many levels of nested groups sit under `name`. Cycle-guarded even though
/// a cycle is refused on write: a database written before that rule existed must
/// not turn a validation or a listing into an infinite walk.
fn nesting_depth(
    state: &GatewayContext,
    name: &str,
    seen: &mut std::collections::HashSet<String>,
) -> Result<usize, ApiError> {
    if !seen.insert(name.to_owned()) {
        return Ok(0);
    }
    let mut depth = 0;
    for (nested, _) in state
        .store
        .route_group_nested(name)
        .map_err(ApiError::storage)?
    {
        depth = depth.max(1 + nesting_depth(state, &nested, seen)?);
    }
    Ok(depth)
}

/// One group's stored shape: strategy and the members a call can reach, with
/// patterns expanded and nested groups expanded in place (inner pauses and
/// switched-off groups respected). The request path and the console's plan both
/// call this, so what the console shows is what a call walks.
pub(crate) fn stored_group_shape(
    state: &GatewayContext,
    name: &str,
) -> Result<GroupShape, ApiError> {
    let strategy = state
        .store
        .route_group_strategy(name)
        .map_err(ApiError::storage)?
        .unwrap_or_else(|| "order".to_owned());
    let declared_patterns = state
        .store
        .route_group_patterns(name)
        .map_err(ApiError::storage)?;
    let pattern_declared = !declared_patterns.is_empty();
    let mut members = Vec::new();
    let mut seen = std::collections::HashSet::new();
    collect_group_members(state, name, 0, &mut Vec::new(), &mut members, &mut seen)?;
    Ok(GroupShape {
        strategy,
        members,
        pattern_declared,
        picked: state
            .store
            .route_group_pick(name)
            .map_err(ApiError::storage)?,
        affinity: state
            .store
            .route_group_affinity(name)
            .map_err(ApiError::storage)?
            .unwrap_or_else(|| "off".to_owned()),
        accounts: state
            .store
            .route_group_accounts(name)
            .map_err(ApiError::storage)?,
        keys: state
            .store
            .route_group_keys(name)
            .map_err(ApiError::storage)?,
        rules: state
            .store
            .route_group_rules(name)
            .map_err(ApiError::storage)?,
    })
}

pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let groups = state.store.route_groups().map_err(ApiError::storage)?;
    let mut disabled_by_group = std::collections::HashMap::new();
    let mut tiers_by_group = std::collections::HashMap::new();
    for group in &groups {
        disabled_by_group.insert(
            group.name.clone(),
            state
                .store
                .route_group_disabled_members(&group.name)
                .map_err(ApiError::storage)?,
        );
        let mut tiers: Vec<((String, String), String)> = state
            .store
            .route_group_member_tiers(&group.name)
            .map_err(ApiError::storage)?
            .into_iter()
            .collect();
        tiers.sort();
        tiers_by_group.insert(group.name.clone(), tiers);
    }
    // Only the free group is collected, so only its count needs the eligible
    // total. Computing it here lets the console say "2,048 of 2,310 shown"
    // instead of presenting a silently truncated list as complete.
    let free_eligible = free_candidates(&state)?.len();
    let payload: Vec<Value> = groups
        .into_iter()
        .map(|group| {
            let is_free = group.name == "free";
            let disabled = disabled_by_group.remove(&group.name).unwrap_or_default();
            let tiers = tiers_by_group.remove(&group.name).unwrap_or_default();
            let mut value = serde_json::json!({
                "name": group.name,
                "description": group.description,
                "strategy": group.strategy,
                "enabled": group.enabled,
                "position": group.position,
                "members": group.members.into_iter()
                    .filter(|(source_id, _, _)| source_id.starts_with("pc_"))
                    .map(|(source_id, model, weight)| {
                    let enabled = !disabled.contains(&(source_id.clone(), model.clone()));
                    serde_json::json!({
                        "source_id": source_id,
                        "model": model,
                        "weight": weight,
                        "enabled": enabled,
                    })
                }).collect::<Vec<_>>(),
                "patterns": group.patterns.iter().map(|(pattern, weight)| {
                    serde_json::json!({ "pattern": pattern, "weight": weight })
                }).collect::<Vec<_>>(),
                "nested": group.nested.iter().map(|(nested, weight)| {
                    serde_json::json!({ "name": nested, "weight": weight })
                }).collect::<Vec<_>>(),
                "picked": group.picked.map(|(source_id, model)| serde_json::json!({
                    "source_id": source_id,
                    "model": model,
                })).unwrap_or(serde_json::Value::Null),
                "affinity": group.affinity,
                "accounts": group.accounts,
                "keys": group.keys,
                "tiers": tiers.into_iter().map(|((source_id, model), tier)| serde_json::json!({
                    "source_id": source_id,
                    "model": model,
                    "tier": tier,
                })).collect::<Vec<_>>(),
                "rules": group.rules.iter().map(|rule| serde_json::json!({
                    "min_tokens": rule.min_tokens,
                    "images": rule.images,
                    "effort": rule.effort,
                    "agents": rule.agents,
                    "targets": rule.targets.iter().map(|(source_id, model)| serde_json::json!({
                        "source_id": source_id,
                        "model": model,
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            });
            if is_free {
                value["eligible"] = serde_json::json!(free_eligible);
                value["limit"] = serde_json::json!(FREE_GROUP_LIMIT);
            }
            value
        })
        .collect();
    Ok(Json(Value::Array(payload)))
}

/// Every connection's models with the groups that already use them.
///
/// The group editor used to load one connection's models at a time through two
/// native selects; finding a model across 30+ connections meant opening each
/// one. The reference Routing page is built the other way round: one catalogue
/// of served models, filtered as the operator types. This endpoint is that
/// catalogue. It reads local state only and never asks an upstream.
pub async fn catalogue(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let groups = state.store.route_groups().map_err(ApiError::storage)?;
    let mut used: std::collections::HashMap<(String, String), Vec<Value>> =
        std::collections::HashMap::new();
    for group in &groups {
        for (position, (source_id, model, _)) in group.members.iter().enumerate() {
            used.entry((source_id.clone(), model.clone()))
                .or_default()
                .push(serde_json::json!({
                    "name": group.name,
                    "position": position,
                }));
        }
    }
    let mut connections = Vec::new();
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        let models = state
            .store
            .provider_connection_models(&connection.id)
            .map_err(ApiError::storage)?;
        let models: Vec<Value> = models
            .into_iter()
            .map(|model| {
                let model_id = model.model.clone();
                let mut value = serde_json::json!({
                    "model": model.model,
                    "display_name": model.display_name,
                    "owned_by": model.owned_by,
                    "context_window": model.context_window,
                    "max_output_tokens": model.max_output_tokens,
                    "modalities": model.modalities,
                    "reasoning": model.reasoning,
                    "free": model.free,
                    "status": model.status,
                    "in_groups": used.get(&(connection.id.clone(), model.model.clone()))
                        .cloned()
                        .unwrap_or_default(),
                });
                // The effective price rides along, as the per-connection models
                // endpoint does: the directory answers "can this be costed?" too.
                if let Some((price, source)) =
                    crate::prices::priced_for(&state, &connection.id, &model_id)
                {
                    value["price"] = serde_json::json!({
                        "input": price.base.input,
                        "output": price.base.output,
                        "cache_read": price.base.cache_read,
                        "cache_write": price.base.cache_write,
                        "over_200k": price.over_200k.map(|over| serde_json::json!({
                            "input": over.input,
                            "output": over.output,
                            "cache_read": over.cache_read,
                            "cache_write": over.cache_write,
                        })),
                        "source": match source {
                            crate::prices::Source::Catalogue => "catalogue",
                            crate::prices::Source::Snapshot => "models.dev",
                        },
                    });
                }
                value
            })
            .collect();
        connections.push(serde_json::json!({
            "id": connection.id,
            "provider_id": connection.provider_id,
            "display_name": connection.display_name,
            "enabled": connection.enabled,
            "capabilities": connection.capabilities,
            "models": models,
        }));
    }
    Ok(Json(serde_json::json!({ "connections": connections })))
}

/// Whether the gateway offers groups it finds itself: the same model served by
/// two or more providers. Off by default because a catalogue with many shared
/// model ids would otherwise add dozens of rows the operator never asked for.
pub const FOUND_GROUPS_SETTING: &str = "groups.found";
/// Providers kept out of every found group, comma-separated provider ids.
pub const FOUND_GROUPS_SKIP_SETTING: &str = "groups.found.skip";
/// Found groups switched off one by one, comma-separated group names.
pub const FOUND_GROUPS_OFF_SETTING: &str = "groups.found.off";

pub(crate) fn found_groups_on(state: &GatewayContext) -> Result<bool, ApiError> {
    Ok(state
        .store
        .setting(FOUND_GROUPS_SETTING)
        .map_err(ApiError::storage)?
        .as_deref()
        == Some("1"))
}

/// A comma-separated setting read as a set. Empty entries are dropped, so a
/// trailing comma from a hand-edited row does not become a provider named "".
fn csv_setting(
    state: &GatewayContext,
    key: &str,
) -> Result<std::collections::BTreeSet<String>, ApiError> {
    Ok(state
        .store
        .setting(key)
        .map_err(ApiError::storage)?
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default())
}

fn save_csv_setting(
    state: &GatewayContext,
    key: &str,
    values: &std::collections::BTreeSet<String>,
) -> Result<(), ApiError> {
    let joined = values.iter().cloned().collect::<Vec<_>>().join(",");
    state
        .store
        .set_setting(key, &joined)
        .map_err(ApiError::storage)
}

/// One found group: the model and every enabled connection that serves it.
struct FoundGroup {
    name: String,
    model: String,
    members: Vec<(String, String, String, String)>, // source, model, display, provider
}

fn found_groups(state: &GatewayContext) -> Result<Vec<FoundGroup>, ApiError> {
    if !found_groups_on(state)? {
        return Ok(Vec::new());
    }
    let skip = csv_setting(state, FOUND_GROUPS_SKIP_SETTING)?;
    let off = csv_setting(state, FOUND_GROUPS_OFF_SETTING)?;
    let mut by_model: std::collections::BTreeMap<String, Vec<(String, String, String, String)>> =
        std::collections::BTreeMap::new();
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        let approved = |capability: &str| {
            connection
                .capabilities
                .iter()
                .any(|value| value == capability)
        };
        if !connection.enabled
            || !approved("chat")
            || !approved("models")
            || skip.contains(&connection.provider_id)
            || !crate::routes::connection_has_credential(state, &connection)
            || !crate::routes::package_is_routable(state, &connection)?
        {
            continue;
        }
        for model in state
            .store
            .provider_connection_models(&connection.id)
            .map_err(ApiError::storage)?
        {
            if model.status == "deprecated" {
                continue;
            }
            by_model.entry(model.model.clone()).or_default().push((
                connection.id.clone(),
                model.model,
                connection.display_name.clone(),
                connection.provider_id.clone(),
            ));
        }
    }
    let existing: std::collections::HashSet<String> = state
        .store
        .route_groups()
        .map_err(ApiError::storage)?
        .into_iter()
        .map(|group| group.name)
        .collect();
    let mut found = Vec::new();
    for (model, mut members) in by_model {
        // The reference calls a group "found" when two or more providers serve
        // the model, not merely two connections of one provider.
        let providers: std::collections::HashSet<&str> = members
            .iter()
            .map(|(_, _, _, provider)| provider.as_str())
            .collect();
        if providers.len() < 2 {
            continue;
        }
        let name = format!("auto-{model}");
        if !valid_name(&name) || existing.contains(&name) || off.contains(&name) {
            continue;
        }
        members.sort_by(|left, right| left.2.cmp(&right.2).then(left.0.cmp(&right.0)));
        found.push(FoundGroup {
            name,
            model,
            members,
        });
    }
    found.sort_by(|left, right| left.model.cmp(&right.model));
    Ok(found)
}

fn found_view(group: &FoundGroup) -> Value {
    serde_json::json!({
        "name": group.name,
        "model": group.model,
        "ref": format!("group/{}", group.name),
        "providers": group.members.iter()
            .map(|(_, _, _, provider)| provider.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        "members": group.members.iter().map(|(source_id, model, display, provider)| {
            serde_json::json!({
                "source_id": source_id,
                "model": model,
                "display_name": display,
                "provider_id": provider,
            })
        }).collect::<Vec<_>>(),
    })
}

/// One member as the planner consumes it: source, model, weight.
type PlannedMember = (String, String, u32);

/// The members of one found group, for the request path. `None` when the name
/// is not a found group (or found groups are switched off), so the caller can
/// fall through to a direct model match.
pub(crate) fn found_group_members(
    state: &GatewayContext,
    name: &str,
) -> Result<Option<Vec<PlannedMember>>, ApiError> {
    let Some(group) = found_groups(state)?
        .into_iter()
        .find(|group| group.name == name)
    else {
        return Ok(None);
    };
    Ok(Some(
        group
            .members
            .into_iter()
            .map(|(source_id, model, _, _)| (source_id, model, 1))
            .collect(),
    ))
}

/// The found groups as the console and `/v1/models` list them. Empty when the
/// switch is off.
pub(crate) fn found_groups_view(state: &GatewayContext) -> Result<Vec<Value>, ApiError> {
    Ok(found_groups(state)?
        .iter()
        .map(found_view)
        .collect::<Vec<_>>())
}

pub async fn found(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    Ok(Json(found_state(&state)?))
}

/// The found-groups state, shared by the three handlers so a switch's answer is
/// the same document a reload reads.
fn found_state(state: &GatewayContext) -> Result<Value, ApiError> {
    let on = found_groups_on(state)?;
    let groups = if on {
        found_groups_view(state)?
    } else {
        Vec::new()
    };
    let skip = csv_setting(state, FOUND_GROUPS_SKIP_SETTING)?;
    let off = csv_setting(state, FOUND_GROUPS_OFF_SETTING)?;
    // Every provider that could feed a found group, so the console can offer a
    // skip switch even for one currently contributing nothing.
    let mut skippable = Vec::new();
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        if !connection.enabled
            || !connection.capabilities.iter().any(|value| value == "chat")
            || !connection
                .capabilities
                .iter()
                .any(|value| value == "models")
        {
            continue;
        }
        skippable.push(serde_json::json!({
            "id": connection.provider_id,
            "name": connection.display_name,
            "skipped": skip.contains(&connection.provider_id),
        }));
    }
    skippable.sort_by(|left, right| {
        left["name"]
            .as_str()
            .unwrap_or_default()
            .cmp(right["name"].as_str().unwrap_or_default())
    });
    skippable.dedup_by(|left, right| left["id"] == right["id"]);
    Ok(serde_json::json!({
        "on": on,
        "groups": groups,
        "skip": skip.iter().cloned().collect::<Vec<_>>(),
        "skippable": skippable,
        "off": off.iter().cloned().collect::<Vec<_>>(),
    }))
}

pub async fn set_found(
    State(state): State<GatewayContext>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let object = body
        .as_object()
        .ok_or_else(|| ApiError::new(400, "INVALID_FOUND_GROUPS"))?;
    let on = object
        .get("on")
        .and_then(Value::as_bool)
        .ok_or_else(|| ApiError::new(400, "INVALID_FOUND_GROUPS"))?;
    state
        .store
        .set_setting(FOUND_GROUPS_SETTING, if on { "1" } else { "0" })
        .map_err(ApiError::storage)?;
    if let Some(skip) = object.get("skip") {
        let list = skip
            .as_array()
            .ok_or_else(|| ApiError::new(400, "INVALID_FOUND_GROUPS"))?;
        if list.len() > 512 {
            return Err(ApiError::new(400, "INVALID_FOUND_GROUPS"));
        }
        let values: std::collections::BTreeSet<String> = list
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| ApiError::new(400, "INVALID_FOUND_GROUPS"))
            })
            .collect::<Result<_, _>>()?;
        save_csv_setting(&state, FOUND_GROUPS_SKIP_SETTING, &values)?;
    }
    Ok(Json(found_state(&state)?))
}

/// Switch one found group off, or back on. Stored by name, so it survives the
/// catalogue changing: a model that disappears and comes back stays off until
/// the operator says otherwise.
pub async fn switch_found(
    State(state): State<GatewayContext>,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    if !name.starts_with("auto-") {
        return Err(ApiError::new(404, "GROUP_NOT_FOUND"));
    }
    let on = body
        .as_object()
        .and_then(|object| object.get("on"))
        .and_then(Value::as_bool)
        .ok_or_else(|| ApiError::new(400, "INVALID_GROUP_SWITCH"))?;
    let mut off = csv_setting(&state, FOUND_GROUPS_OFF_SETTING)?;
    if on {
        off.remove(&name);
    } else {
        off.insert(name.clone());
    }
    save_csv_setting(&state, FOUND_GROUPS_OFF_SETTING, &off)?;
    Ok(Json(found_state(&state)?))
}

pub async fn save(
    State(state): State<GatewayContext>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let invalid = || ApiError::new(400, "INVALID_ROUTE_GROUP");
    let object = body.as_object().ok_or_else(invalid)?;
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "name"
                | "description"
                | "members"
                | "strategy"
                | "patterns"
                | "nested"
                | "picked"
                | "affinity"
                | "accounts"
                | "keys"
                | "rules"
                | "tiers"
        )
    }) {
        return Err(invalid());
    }
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if !valid_name(name) {
        return Err(invalid());
    }
    let description = object
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    // `None` keeps the stored strategy. The automatic `free` collection saves
    // members without echoing a strategy, and an operator's choice must survive
    // that; sending an unknown value is refused rather than defaulted, so a typo
    // cannot silently look like it worked.
    let strategy = match object.get("strategy") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let value = value.as_str().ok_or_else(invalid)?;
            // A built-in, or `<short>/<name>` of a strategy an enabled gateway
            // package declares. Anything else is a typo, and defaulting it to
            // the listed order would hide that.
            let accepted = gateway_storage::groups::STRATEGIES.contains(&value)
                || (crate::strategies::is_plugin_strategy(value)
                    && crate::strategies::declares(&state, value));
            if !accepted {
                return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_STRATEGY"));
            }
            Some(value.to_owned())
        }
    };
    let members_value = object
        .get("members")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    // The auto-collected `free` group can legitimately exceed the manual cap; a
    // hand-managed group still may not, because those are deliberate choices and a
    // 200-entry manual chain is not something a client call should walk.
    let cap = if name == "free" {
        FREE_GROUP_LIMIT
    } else {
        MAX_GROUP_MEMBERS
    };
    if members_value.len() > cap {
        return Err(invalid());
    }
    let mut members: Vec<(String, String, u32)> = Vec::with_capacity(members_value.len());
    let mut disabled: Vec<(String, String)> = Vec::new();
    // Patterns are optional: a save that does not name them keeps the stored
    // ones, so the console's member-only saves cannot wipe a pattern.
    let mut patterns: Option<Vec<(String, u32)>> = None;
    if let Some(value) = object.get("patterns") {
        let list = value.as_array().ok_or_else(invalid)?;
        if list.len() > MAX_GROUP_PATTERNS {
            return Err(invalid());
        }
        let mut parsed = Vec::with_capacity(list.len());
        for entry in list {
            let entry = entry.as_object().ok_or_else(invalid)?;
            if entry
                .keys()
                .any(|key| !matches!(key.as_str(), "pattern" | "weight"))
            {
                return Err(invalid());
            }
            let raw = entry
                .get("pattern")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            // A pattern that does not parse is refused rather than stored: it
            // would match nothing forever and look like a broken group.
            if parse_pattern(raw).is_none() {
                return Err(ApiError::new(400, "INVALID_GROUP_PATTERN"));
            }
            let weight = match entry.get("weight") {
                None | Some(Value::Null) => 1,
                Some(value) => {
                    let weight = value.as_u64().ok_or_else(invalid)?;
                    if weight < u64::from(gateway_storage::groups::MIN_WEIGHT)
                        || weight > u64::from(gateway_storage::groups::MAX_WEIGHT)
                    {
                        return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_WEIGHT"));
                    }
                    weight as u32
                }
            };
            parsed.push((raw.trim().to_owned(), weight));
        }
        patterns = Some(parsed);
    }
    // Nested groups are optional too. A save that says nothing about them keeps
    // the stored references, so the console's member-only saves (and the
    // automatic `free` collection) cannot silently unnest a group.
    let mut nested: Option<Vec<(String, u32)>> = None;
    if let Some(value) = object.get("nested") {
        let list = value.as_array().ok_or_else(invalid)?;
        if list.len() > MAX_GROUP_NESTED {
            return Err(invalid());
        }
        let mut parsed = Vec::with_capacity(list.len());
        let mut seen = std::collections::HashSet::new();
        for entry in list {
            let entry = entry.as_object().ok_or_else(invalid)?;
            if entry
                .keys()
                .any(|key| !matches!(key.as_str(), "name" | "weight"))
            {
                return Err(invalid());
            }
            let target = entry
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .ok_or_else(invalid)?;
            if !valid_name(target) {
                return Err(invalid());
            }
            // A group naming itself is the shortest cycle. Refused with its own
            // code so the console can explain it instead of saying "invalid".
            if target == name {
                return Err(ApiError::new(400, "GROUP_NESTING_CYCLE"));
            }
            if !state
                .store
                .route_group_exists(target)
                .map_err(ApiError::storage)?
            {
                return Err(ApiError::new(400, "GROUP_NESTED_MISSING"));
            }
            let weight = match entry.get("weight") {
                None | Some(Value::Null) => 1,
                Some(value) => {
                    let weight = value.as_u64().ok_or_else(invalid)?;
                    if weight < u64::from(gateway_storage::groups::MIN_WEIGHT)
                        || weight > u64::from(gateway_storage::groups::MAX_WEIGHT)
                    {
                        return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_WEIGHT"));
                    }
                    weight as u32
                }
            };
            if seen.insert(target.to_owned()) {
                parsed.push((target.to_owned(), weight));
            }
        }
        // `target` already reaching this group means adding the reference closes
        // a loop. The stored graph is acyclic, so only an edge through `name` can
        // be new: a cycle among the other entries is not something this save can
        // create.
        for (target, _) in &parsed {
            let mut visited = std::collections::HashSet::new();
            if reaches_group(&state, target, name, 0, &mut visited)? {
                return Err(ApiError::new(400, "GROUP_NESTING_CYCLE"));
            }
            let mut visited = std::collections::HashSet::new();
            if nesting_depth(&state, target, &mut visited)? + 1 > MAX_GROUP_DEPTH {
                return Err(ApiError::new(400, "GROUP_NESTING_TOO_DEEP"));
            }
        }
        nested = Some(parsed);
    }
    for entry in members_value {
        let entry = entry.as_object().ok_or_else(invalid)?;
        if entry
            .keys()
            .any(|key| !matches!(key.as_str(), "source_id" | "model" | "weight" | "enabled"))
        {
            return Err(invalid());
        }
        let source_id = entry
            .get("source_id")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let model = entry
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        if model.is_empty() || model.len() > 256 || model.contains('@') {
            return Err(invalid());
        }
        let enabled = match entry.get("enabled") {
            None | Some(Value::Null) => true,
            Some(value) => value.as_bool().ok_or_else(invalid)?,
        };
        // A weight outside the range is refused rather than clamped: silently
        // turning 5000 into 1000 would make the saved group differ from what the
        // operator typed, and the difference would only show up as traffic.
        let weight = match entry.get("weight") {
            None | Some(Value::Null) => 1,
            Some(value) => {
                let weight = value.as_u64().ok_or_else(invalid)?;
                if weight < u64::from(gateway_storage::groups::MIN_WEIGHT)
                    || weight > u64::from(gateway_storage::groups::MAX_WEIGHT)
                {
                    return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_WEIGHT"));
                }
                weight as u32
            }
        };
        if !enabled {
            disabled.push((source_id.to_owned(), model.to_owned()));
        }
        members.push((source_id.to_owned(), model.to_owned(), weight));
    }

    // A name that shadows an alias or a real model would silently capture calls
    // meant for something else. Refused here rather than resolved by precedence,
    // because precedence changes behaviour without telling anyone.
    let is_new = !state
        .store
        .route_group_exists(name)
        .map_err(ApiError::storage)?;
    if is_new {
        let conflicts = state
            .store
            .route_name_conflicts(name)
            .map_err(ApiError::storage)?;
        if !conflicts.is_empty() {
            return Err(ApiError::new(400, "GROUP_NAME_CONFLICT"));
        }
    }

    // For the automatically collected group, remember what the operator did by
    // hand. This is computed on the *submitted* list, before invalid rows are
    // filtered: a model that merely went stale must not be recorded as a
    // deliberate removal, or it would never come back when the source recovers.
    let (excluded, restored) = if name == "free" {
        let previous = state
            .store
            .route_group_members(name)
            .map_err(ApiError::storage)?;
        let requested: std::collections::HashSet<(String, String)> = members
            .iter()
            .map(|(source_id, model, _)| (source_id.clone(), model.clone()))
            .collect();
        let previous_pairs: Vec<(String, String)> = previous
            .into_iter()
            .map(|(source_id, model, _)| (source_id, model))
            .collect();
        let previous_set: std::collections::HashSet<(String, String)> =
            previous_pairs.iter().cloned().collect();
        let excluded: Vec<(String, String)> = previous_pairs
            .into_iter()
            .filter(|member| !requested.contains(member))
            .collect();
        let restored: Vec<(String, String)> = members
            .iter()
            .map(|(source_id, model, _)| (source_id.clone(), model.clone()))
            .filter(|member| !previous_set.contains(member))
            .collect();
        (excluded, restored)
    } else {
        (Vec::new(), Vec::new())
    };

    // Every member must be a live Provider connection, or the group advertises
    // a target that fails the moment it is reached. The one exception is the
    // automatically collected `free` group: its rows are produced by the
    // catalogue, so a stale row the operator never typed must not block a
    // reorder. Those rows are dropped (`sync_free_group` does the same pruning
    // on its own schedule).
    let auto = name == "free";
    let mut callable: Vec<(String, String, u32)> = Vec::with_capacity(members.len());
    for (source_id, model, weight) in members {
        if !source_id.starts_with("pc_") {
            return Err(crate::retirement::legacy_target_error());
        }
        if crate::routes::available_connection(&state, &source_id, &model)?.is_some() {
            callable.push((source_id, model, weight));
        } else if !auto {
            return Err(ApiError::new(400, "INVALID_ROUTE_GROUP"));
        }
    }
    let members = callable;

    // ---- request-shaped controls -----------------------------------------
    // These are validated against the final member list, so a pick or a rule can
    // never name something the group does not contain.
    let member_pairs: std::collections::HashSet<(String, String)> = members
        .iter()
        .map(|(source_id, model, _)| (source_id.clone(), model.clone()))
        .collect();
    let stored_strategy = state
        .store
        .route_group_strategy(name)
        .map_err(ApiError::storage)?
        .unwrap_or_else(|| "order".to_owned());
    let effective_strategy = strategy.clone().unwrap_or(stored_strategy);
    // `None` keeps the stored pick, `Some(None)` clears it.
    let picked = match object.get("picked") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(value) => {
            let entry = value.as_object().ok_or_else(invalid)?;
            if entry
                .keys()
                .any(|key| !matches!(key.as_str(), "source_id" | "model"))
            {
                return Err(invalid());
            }
            let source_id = entry
                .get("source_id")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            let model = entry
                .get("model")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            let pair = (source_id.to_owned(), model.to_owned());
            if !member_pairs.contains(&pair) {
                return Err(ApiError::new(400, "GROUP_PICKED_MISSING"));
            }
            Some(Some(pair))
        }
    };
    let affinity = match object.get("affinity") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let value = value.as_str().ok_or_else(invalid)?;
            if !matches!(value, "off" | "session" | "turn" | "auto" | "strict") {
                return Err(ApiError::new(400, "INVALID_GROUP_AFFINITY"));
            }
            Some(value.to_owned())
        }
    };
    let accounts = match object.get("accounts") {
        None => None,
        Some(value) => {
            let list = value.as_array().ok_or_else(invalid)?;
            if list.len() > MAX_GROUP_ACCOUNTS {
                return Err(invalid());
            }
            let mut out = Vec::with_capacity(list.len());
            for entry in list {
                let id = entry.as_str().ok_or_else(invalid)?;
                if !id.starts_with("pc_")
                    || state
                        .store
                        .provider_connection(id)
                        .map_err(ApiError::storage)?
                        .is_none()
                {
                    return Err(ApiError::new(400, "INVALID_GROUP_ACCOUNT"));
                }
                if !out.iter().any(|seen| seen == id) {
                    out.push(id.to_owned());
                }
            }
            Some(out)
        }
    };
    let keys = match object.get("keys") {
        None => None,
        Some(value) => {
            let list = value.as_array().ok_or_else(invalid)?;
            if list.len() > MAX_GROUP_BOUND_KEYS {
                return Err(invalid());
            }
            let known: std::collections::HashSet<String> = state
                .store
                .keys()
                .map_err(ApiError::storage)?
                .into_iter()
                .map(|key| key.id)
                .collect();
            let mut out = Vec::with_capacity(list.len());
            for entry in list {
                let id = entry.as_str().ok_or_else(invalid)?;
                if !known.contains(id) {
                    return Err(ApiError::new(400, "INVALID_GROUP_KEY"));
                }
                if !out.iter().any(|seen| seen == id) {
                    out.push(id.to_owned());
                }
            }
            Some(out)
        }
    };
    // A member's speed preference (`fast` / `ultrafast`, magpie's Group.Fast /
    // Group.Ultra). Absent keeps the stored set; `standard` clears it. Each
    // entry names a member of this group, like a rule target.
    let tiers = match object.get("tiers") {
        None => None,
        Some(value) => {
            let list = value.as_array().ok_or_else(invalid)?;
            if list.len() > MAX_GROUP_MEMBERS {
                return Err(invalid());
            }
            let mut out: Vec<((String, String), String)> = Vec::with_capacity(list.len());
            for entry in list {
                let entry = entry.as_object().ok_or_else(invalid)?;
                if entry
                    .keys()
                    .any(|key| !matches!(key.as_str(), "source_id" | "model" | "tier"))
                {
                    return Err(invalid());
                }
                let source_id = entry
                    .get("source_id")
                    .and_then(Value::as_str)
                    .ok_or_else(invalid)?;
                let model = entry
                    .get("model")
                    .and_then(Value::as_str)
                    .ok_or_else(invalid)?;
                let tier = entry
                    .get("tier")
                    .and_then(Value::as_str)
                    .and_then(gateway_domain::ServiceTier::parse)
                    .ok_or_else(|| ApiError::new(400, "INVALID_GROUP_TIER"))?;
                let pair = (source_id.to_owned(), model.to_owned());
                if !member_pairs.contains(&pair) {
                    return Err(ApiError::new(400, "INVALID_GROUP_TIER"));
                }
                if tier == gateway_domain::ServiceTier::Standard {
                    out.retain(|(existing, _)| existing != &pair);
                    continue;
                }
                out.retain(|(existing, _)| existing != &pair);
                out.push((pair, tier.as_str().to_owned()));
            }
            Some(out)
        }
    };
    let rules = match object.get("rules") {
        None => None,
        Some(value) => {
            let list = value.as_array().ok_or_else(invalid)?;
            if list.len() > MAX_GROUP_RULES {
                return Err(invalid());
            }
            let mut parsed = Vec::with_capacity(list.len());
            for entry in list {
                let entry = entry.as_object().ok_or_else(invalid)?;
                if entry.keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "min_tokens" | "images" | "effort" | "agents" | "targets"
                    )
                }) {
                    return Err(invalid());
                }
                let min_tokens = match entry.get("min_tokens") {
                    None | Some(Value::Null) => 0,
                    Some(value) => {
                        let value = value.as_u64().ok_or_else(invalid)?;
                        if value > u64::from(MAX_RULE_TOKENS) {
                            return Err(ApiError::new(400, "INVALID_GROUP_RULE"));
                        }
                        value as u32
                    }
                };
                let images = match entry.get("images") {
                    None | Some(Value::Null) => false,
                    Some(value) => value.as_bool().ok_or_else(invalid)?,
                };
                let effort = match entry.get("effort") {
                    None | Some(Value::Null) => None,
                    Some(value) => {
                        let value = value.as_str().ok_or_else(invalid)?;
                        let ok = value == "on" || crate::plan_context::effort_rank(value).is_some();
                        if !ok {
                            return Err(ApiError::new(400, "INVALID_GROUP_RULE"));
                        }
                        Some(value.to_owned())
                    }
                };
                let agents = match entry.get("agents") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(value) => {
                        let list = value.as_array().ok_or_else(invalid)?;
                        if list.len() > 8 {
                            return Err(ApiError::new(400, "INVALID_GROUP_RULE"));
                        }
                        let mut out = Vec::with_capacity(list.len());
                        for agent in list {
                            let agent = agent
                                .as_str()
                                .map(str::trim)
                                .filter(|agent| {
                                    !agent.is_empty()
                                        && agent.len() <= 64
                                        && agent.chars().all(|ch| !ch.is_control())
                                })
                                .ok_or_else(|| ApiError::new(400, "INVALID_GROUP_RULE"))?;
                            let agent = agent.to_lowercase();
                            if !out.contains(&agent) {
                                out.push(agent);
                            }
                        }
                        out
                    }
                };
                let targets_value = entry
                    .get("targets")
                    .and_then(Value::as_array)
                    .ok_or_else(invalid)?;
                if targets_value.is_empty() || targets_value.len() > MAX_RULE_TARGETS {
                    return Err(ApiError::new(400, "INVALID_GROUP_RULE"));
                }
                let mut targets = Vec::with_capacity(targets_value.len());
                for target in targets_value {
                    let target = target.as_object().ok_or_else(invalid)?;
                    if target
                        .keys()
                        .any(|key| !matches!(key.as_str(), "source_id" | "model"))
                    {
                        return Err(invalid());
                    }
                    let source_id = target
                        .get("source_id")
                        .and_then(Value::as_str)
                        .ok_or_else(invalid)?;
                    let model = target
                        .get("model")
                        .and_then(Value::as_str)
                        .ok_or_else(invalid)?;
                    let pair = (source_id.to_owned(), model.to_owned());
                    // A rule may only send a turn to a member of its own group.
                    if !member_pairs.contains(&pair) {
                        return Err(ApiError::new(400, "INVALID_GROUP_RULE"));
                    }
                    if !targets
                        .iter()
                        .any(|(source, entry)| source == &pair.0 && entry == &pair.1)
                    {
                        targets.push(pair);
                    }
                }
                let rule = gateway_storage::groups::GroupRule {
                    min_tokens,
                    images,
                    effort,
                    agents,
                    targets,
                };
                if !rule.has_condition() {
                    return Err(ApiError::new(400, "GROUP_RULE_NO_CONDITION"));
                }
                parsed.push(rule);
            }
            Some(parsed)
        }
    };
    // A manual group must name the member it sends every request to. The check
    // uses what the save would leave stored, so clearing the pick or removing
    // its member fails here instead of at the first call.
    if effective_strategy == "manual" {
        // `free` is collected automatically: its members change without an edit,
        // so a fixed member would fail as soon as that model leaves the catalogue.
        if name == "free" {
            return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_STRATEGY"));
        }
        let effective_pick = match &picked {
            Some(value) => value.clone(),
            None => state
                .store
                .route_group_pick(name)
                .map_err(ApiError::storage)?,
        };
        match effective_pick {
            Some(pair) if member_pairs.contains(&pair) => {}
            Some(_) => return Err(ApiError::new(400, "GROUP_PICKED_MISSING")),
            None => return Err(ApiError::new(400, "GROUP_PICKED_REQUIRED")),
        }
    }

    state
        .store
        .save_route_group(name, description, strategy.as_deref(), &members, now_ms())
        .map_err(ApiError::storage)?;
    // Persist the paused members after the member list exists. Pairs whose
    // member was dropped above are removed rather than left to hide a later
    // re-add.
    let present: std::collections::HashSet<(String, String)> = members
        .iter()
        .map(|(source_id, model, _)| (source_id.clone(), model.clone()))
        .collect();
    disabled.retain(|pair| present.contains(pair));
    state
        .store
        .replace_route_group_disabled_members(name, &disabled)
        .map_err(ApiError::storage)?;
    if let Some(tiers) = &tiers {
        let present_tiers: Vec<((String, String), String)> = tiers
            .iter()
            .filter(|(pair, _)| present.contains(pair))
            .cloned()
            .collect();
        state
            .store
            .replace_route_group_member_tiers(name, &present_tiers)
            .map_err(ApiError::storage)?;
    }
    if let Some(patterns) = patterns {
        state
            .store
            .save_route_group_patterns(name, &patterns)
            .map_err(ApiError::storage)?;
    }
    if let Some(nested) = nested {
        state
            .store
            .save_route_group_nested(name, &nested)
            .map_err(ApiError::storage)?;
    }
    if let Some(picked) = &picked {
        state
            .store
            .set_route_group_pick(
                name,
                picked
                    .as_ref()
                    .map(|(source_id, model)| (source_id.as_str(), model.as_str())),
            )
            .map_err(ApiError::storage)?;
    }
    if let Some(affinity) = &affinity {
        state
            .store
            .set_route_group_affinity(name, affinity)
            .map_err(ApiError::storage)?;
    }
    if let Some(accounts) = &accounts {
        state
            .store
            .save_route_group_accounts(name, accounts)
            .map_err(ApiError::storage)?;
    }
    if let Some(keys) = &keys {
        state
            .store
            .save_route_group_keys(name, keys)
            .map_err(ApiError::storage)?;
    }
    if let Some(rules) = &rules {
        state
            .store
            .save_route_group_rules(name, rules)
            .map_err(ApiError::storage)?;
    }
    // Persist the operator's explicit removals and restores. Doing this after the
    // member write means the group the response describes already matches the
    // list; a failed exclusion write surfaces as an error the operator can retry.
    if name == "free" {
        state
            .store
            .update_route_group_exclusions(name, &restored, &excluded, now_ms())
            .map_err(ApiError::storage)?;
    }
    let saved = state
        .store
        .route_group_members(name)
        .map_err(ApiError::storage)?;
    let disabled_saved = state
        .store
        .route_group_disabled_members(name)
        .map_err(ApiError::storage)?;
    let patterns_saved = state
        .store
        .route_group_patterns(name)
        .map_err(ApiError::storage)?;
    let nested_saved = state
        .store
        .route_group_nested(name)
        .map_err(ApiError::storage)?;
    let picked_saved = state
        .store
        .route_group_pick(name)
        .map_err(ApiError::storage)?;
    let affinity_saved = state
        .store
        .route_group_affinity(name)
        .map_err(ApiError::storage)?
        .unwrap_or_else(|| "off".to_owned());
    let accounts_saved = state
        .store
        .route_group_accounts(name)
        .map_err(ApiError::storage)?;
    let keys_saved = state
        .store
        .route_group_keys(name)
        .map_err(ApiError::storage)?;
    let rules_saved = state
        .store
        .route_group_rules(name)
        .map_err(ApiError::storage)?;
    let saved_strategy = state
        .store
        .route_group_strategy(name)
        .map_err(ApiError::storage)?
        .unwrap_or_else(|| "order".to_owned());
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "name": name,
            "description": description,
            "strategy": saved_strategy,
            "members": saved.into_iter().map(|(source_id, model, weight)| {
                let enabled = !disabled_saved.contains(&(source_id.clone(), model.clone()));
                serde_json::json!({
                    "source_id": source_id,
                    "model": model,
                    "weight": weight,
                    "enabled": enabled,
                })
            }).collect::<Vec<_>>(),
            "patterns": patterns_saved.into_iter().map(|(pattern, weight)| {
                serde_json::json!({ "pattern": pattern, "weight": weight })
            }).collect::<Vec<_>>(),
            "nested": nested_saved.into_iter().map(|(nested, weight)| {
                serde_json::json!({ "name": nested, "weight": weight })
            }).collect::<Vec<_>>(),
            "picked": picked_saved.map(|(source_id, model)| serde_json::json!({
                "source_id": source_id,
                "model": model,
            })).unwrap_or(serde_json::Value::Null),
            "affinity": affinity_saved,
            "accounts": accounts_saved,
            "keys": keys_saved,
            "tiers": tiers_json(&state, name)?,
            "rules": rules_saved.iter().map(|rule| serde_json::json!({
                "min_tokens": rule.min_tokens,
                "images": rule.images,
                "effort": rule.effort,
                "agents": rule.agents,
                "targets": rule.targets.iter().map(|(source_id, model)| serde_json::json!({
                    "source_id": source_id,
                    "model": model,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })),
    ))
}

/// One group's fast-mode members as the console reads them: a list of
/// `{source_id, model, tier}` sorted, empty when every member is standard.
fn tiers_json(state: &GatewayContext, name: &str) -> Result<Vec<Value>, ApiError> {
    let mut tiers: Vec<((String, String), String)> = state
        .store
        .route_group_member_tiers(name)
        .map_err(ApiError::storage)?
        .into_iter()
        .collect();
    tiers.sort();
    Ok(tiers
        .into_iter()
        .map(|((source_id, model), tier)| {
            serde_json::json!({ "source_id": source_id, "model": model, "tier": tier })
        })
        .collect())
}

/// The order this group will actually use, with the reason each member stands
/// where it does.
///
/// Computed by the same function the request path calls, so the console cannot
/// show an order the gateway does not use. Loaded only when an operator opens a
/// group: a `free` group can hold thousands of members and this walks all of
/// them.
/// Optional turn facts for a plan preview: what a rule would do with a turn of
/// this length, image, reasoning level and agent. A real call fills the same
/// fields from its body and headers; the preview never writes an affinity hold.
#[derive(Debug, Default, serde::Deserialize)]
pub struct PlanQuery {
    pub tokens: Option<u32>,
    pub images: Option<bool>,
    pub effort: Option<String>,
    pub agent: Option<String>,
    pub session: Option<String>,
    /// True when the request being previewed is a tool result (inside a turn).
    /// The preview cannot derive it from a body it was not given, so a caller
    /// may state it; omitted means a user turn.
    pub within_turn: Option<bool>,
}

pub async fn plan(
    State(state): State<GatewayContext>,
    Path(name): Path<String>,
    axum::extract::Query(query): axum::extract::Query<PlanQuery>,
) -> Result<Json<Value>, ApiError> {
    if state
        .store
        .route_group_strategy(&name)
        .map_err(ApiError::storage)?
        .is_none()
    {
        return Err(ApiError::new(404, "GROUP_NOT_FOUND"));
    }
    let effort = match query.effort.as_deref() {
        None => None,
        Some("off" | "none") => Some("none".to_owned()),
        Some(level) if crate::plan_context::effort_rank(level).is_some() => Some(level.to_owned()),
        Some(_) => return Err(ApiError::new(400, "INVALID_GROUP_PLAN_PREVIEW")),
    };
    let ctx = crate::plan_context::PlanContext {
        key_id: None,
        agent: query.agent.map(|agent| agent.trim().to_lowercase()),
        // A bare value is a client's session header; a prefixed one names a
        // stored hold directly (a UI debugging a derived opening key).
        session: query.session.map(|session| {
            if session.starts_with("header:") || session.starts_with("opening:") {
                session
            } else {
                format!("header:{session}")
            }
        }),
        estimated_tokens: query.tokens.unwrap_or(0),
        has_image: query.images.unwrap_or(false),
        effort,
        within_turn: query.within_turn.unwrap_or(false),
    };
    let Some(resolved) = crate::routes::resolve_stored_group(&state, &name, &ctx)? else {
        return Err(ApiError::new(404, "GROUP_NOT_FOUND"));
    };
    let shape = resolved.shape;
    let strategy = shape.strategy.clone();
    let members = resolved.members;
    let mut pinned = resolved.pinned;
    // The preview shows what a call in this conversation would use, but does not
    // create or move the hold: reading a plan must not change routing.
    let hold = crate::routes::affinity_hold(
        &state,
        &name,
        &shape.affinity,
        &members,
        ctx.session.as_deref(),
        now_ms(),
        ctx.within_turn,
    )?;
    let strict_hold = if shape.affinity == "strict" {
        hold.clone()
    } else {
        None
    };
    if let Some((source_id, model)) = &hold {
        pinned.retain(|(source, entry)| !(source == source_id && entry == model));
        pinned.insert(0, (source_id.clone(), model.clone()));
    }
    let patterns = state
        .store
        .route_group_patterns(&name)
        .map_err(ApiError::storage)?;
    let nested = state
        .store
        .route_group_nested(&name)
        .map_err(ApiError::storage)?;
    if members
        .iter()
        .any(|(source_id, _, _)| !source_id.starts_with("pc_"))
    {
        return Err(crate::retirement::legacy_target_error());
    }
    let now = now_ms();
    let cooldowns = state
        .store
        .live_connection_cooldowns(now)
        .map_err(ApiError::storage)?;
    let (planned, strategy_fallback) =
        crate::routes::plan_group(&state, &name, &strategy, &members, &pinned, &mut Vec::new())?;
    if let Some((source_id, model)) = &strict_hold {
        let stayed = planned
            .first()
            .is_some_and(|(connection, entry)| &connection.id == source_id && entry == model);
        if !stayed {
            return Err(ApiError::new(409, "GROUP_AFFINITY_STRICT"));
        }
    }
    let mut entries = Vec::with_capacity(planned.len());
    for (position, (connection, model)) in planned.into_iter().enumerate() {
        let allowance = state.allowances.get(&connection.id);
        let cooling = cooldowns
            .get(&(connection.id.clone(), model.clone()))
            .map(|(until, reason)| (*until, reason.clone()));
        // The state names what an operator needs to act on. `unknown` is its own
        // state, never folded into "spent": a connection we cannot read is a
        // different problem from an account with nothing left.
        let (state_name, reason) = match &cooling {
            Some((_, reason)) => ("cooling", reason.clone()),
            None => match &allowance {
                Some(reading) if reading.spent => ("spent", "allowance_used_up".to_owned()),
                Some(reading) if reading.is_known() => ("ready", "allowance_known".to_owned()),
                _ => ("unknown", "allowance_unknown".to_owned()),
            },
        };
        entries.push(serde_json::json!({
            "source_id": connection.id,
            "model": model,
            "position": position,
            "state": state_name,
            "reason": reason,
            "cooling_until": cooling.map(|(until, _)| until),
            "expires_at": allowance.as_ref().and_then(|reading| reading.expires_at),
            "left_share": allowance.as_ref().and_then(|reading| reading.left_share),
            "provenance": allowance.as_ref().map(|reading| reading.provenance.clone()),
            "read_at": allowance.as_ref().map(|reading| reading.read_at),
            // The vendor's own report, when one is fresh, and whether it pushed
            // this member behind the ready ones. Absent is unknown, never 0.
            "load": state.metrics.load_of(&model, now),
            "busy": state.metrics.load_of(&model, now).is_some_and(|percent| {
                crate::metrics::busy_threshold() > 0 && percent > crate::metrics::busy_threshold()
            }),
        }));
    }
    Ok(Json(serde_json::json!({
        "name": name,
        "strategy": strategy,
        // Present only when a plugin strategy could not be used: the order shown
        // is then the listed one, and the console must say so.
        "strategy_fallback": strategy_fallback,
        "members": entries,
        // The declared patterns and what each matches now, so the console can
        // show "opencode-free/*: 467 models" instead of a bare string. A pattern
        // is counted over every model it matches, not only over the ones the
        // strategy placed, because the operator is judging the pattern itself.
        "patterns": patterns.iter().map(|(raw, weight)| {
            let matched = parse_pattern(raw)
                .map(|pattern| {
                    state
                        .store
                        .provider_connections()
                        .map(|connections| {
                            connections
                                .iter()
                                .filter(|connection| {
                                    pattern.provider == "*"
                                        || connection.provider_id == pattern.provider
                                })
                                .filter_map(|connection| {
                                    state
                                        .store
                                        .provider_connection_models(&connection.id)
                                        .ok()
                                })
                                .flatten()
                                .filter(|model| {
                                    model.status != "deprecated"
                                        && (!pattern.free_only || model.free)
                                        && glob_matches(&pattern.glob, &model.model)
                                })
                                .count()
                        })
                        .unwrap_or(0)
                })
                .unwrap_or(0);
            serde_json::json!({
                "pattern": raw,
                "weight": weight,
                "matched": matched,
            })
        }).collect::<Vec<_>>(),
        // Nested references as stored, so the plan panel can name the groups
        // whose members appear above instead of showing them as a flat list.
        "nested": nested.iter().map(|(nested, weight)| {
            serde_json::json!({ "name": nested, "weight": weight })
        }).collect::<Vec<_>>(),
        // The group's request-shaped controls, so the editor can show what a
        // call would use even though a preview has no request to match.
        "picked": shape.picked.map(|(source_id, model)| serde_json::json!({
            "source_id": source_id,
            "model": model,
        })).unwrap_or(serde_json::Value::Null),
        "affinity": shape.affinity,
        "accounts": shape.accounts,
        "keys": shape.keys,
        "tiers": tiers_json(&state, &name)?,
        "rules": shape.rules.iter().map(|rule| serde_json::json!({
            "min_tokens": rule.min_tokens,
            "images": rule.images,
            "effort": rule.effort,
            "agents": rule.agents,
            "targets": rule.targets.iter().map(|(source_id, model)| serde_json::json!({
                "source_id": source_id,
                "model": model,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })))
}

/// Switch one group on or off. A switched-off group stays listed with its
/// members; a call naming it is refused instead of falling through to another
/// group or a model of the same name, so "off" cannot be mistaken for "absent".
pub async fn switch(
    State(state): State<GatewayContext>,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let on = body
        .as_object()
        .and_then(|object| object.get("on"))
        .and_then(Value::as_bool)
        .ok_or_else(|| ApiError::new(400, "INVALID_GROUP_SWITCH"))?;
    let changed = state
        .store
        .set_route_group_enabled(&name, on)
        .map_err(ApiError::storage)?;
    if !changed {
        return Err(ApiError::new(404, "GROUP_NOT_FOUND"));
    }
    Ok(Json(serde_json::json!({ "name": name, "enabled": on })))
}

/// Save the list order. Names not mentioned keep their relative order after the
/// ones that are, so a partial list is not a way to lose groups.
pub async fn order(
    State(state): State<GatewayContext>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let names: Vec<String> = body
        .as_object()
        .and_then(|object| object.get("order"))
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::new(400, "INVALID_GROUP_ORDER"))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| ApiError::new(400, "INVALID_GROUP_ORDER"))
        })
        .collect::<Result<_, _>>()?;
    if names.len() > 512 {
        return Err(ApiError::new(400, "INVALID_GROUP_ORDER"));
    }
    let mut seen = std::collections::HashSet::new();
    if names.iter().any(|name| !seen.insert(name.clone())) {
        return Err(ApiError::new(400, "INVALID_GROUP_ORDER"));
    }
    let existing = state.store.route_groups().map_err(ApiError::storage)?;
    let known: std::collections::HashSet<&str> =
        existing.iter().map(|group| group.name.as_str()).collect();
    if names.iter().any(|name| !known.contains(name.as_str())) {
        return Err(ApiError::new(404, "GROUP_NOT_FOUND"));
    }
    let mut place = 0i64;
    for name in &names {
        state
            .store
            .set_route_group_position(name, place)
            .map_err(ApiError::storage)?;
        place += 1;
    }
    for group in &existing {
        if names.iter().any(|name| name == &group.name) {
            continue;
        }
        state
            .store
            .set_route_group_position(&group.name, place)
            .map_err(ApiError::storage)?;
        place += 1;
    }
    Ok(Json(serde_json::json!({ "order": names })))
}

pub async fn delete(
    State(state): State<GatewayContext>,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    // `auto` and `free` are part of the product contract: clients call them by
    // name, and the console is built around them. Deleting one used to be
    // possible, which left the page and the routing contract disagreeing about
    // whether the group exists. Refuse the system names here, not only in the UI.
    if name == "auto" || name == "free" {
        return Err(ApiError::new(400, "SYSTEM_GROUP_PROTECTED"));
    }
    let removed = state
        .store
        .delete_route_group(&name)
        .map_err(ApiError::storage)?;
    if !removed {
        return Err(ApiError::new(404, "GROUP_NOT_FOUND"));
    }
    // A reference from an outer group would otherwise point at a name that no
    // longer resolves. Removing it is the honest outcome: the operator deleted
    // the group, not merely switched it off.
    state
        .store
        .remove_route_group_nested_refs(&name)
        .map_err(ApiError::storage)?;
    Ok(StatusCode::NO_CONTENT)
}

/// A cap that keeps one client call from becoming an unbounded series of upstream
/// attempts. Same reasoning as `MAX_ROUTE_TARGETS`.
pub const MAX_GROUP_MEMBERS: usize = 16;

/// Patterns one group may declare. A pattern can match many models, so a few
/// express a large group; the cap bounds a hand-written list, not its expansion.
pub const MAX_GROUP_PATTERNS: usize = 16;

/// Groups one group may hold as members directly. Nesting multiplies what a
/// single call can reach, so the direct list stays short even though the depth
/// cap allows each of those to hold more.
pub const MAX_GROUP_NESTED: usize = 8;

/// Accounts a group may be held to. A bound list is a whitelist, so this bounds
/// a hand-written one, not the number of connections on the machine.
pub const MAX_GROUP_ACCOUNTS: usize = 64;

/// Gateway keys a group may be bound to. Same reasoning as the account cap.
pub const MAX_GROUP_BOUND_KEYS: usize = 64;

/// Turn rules one group may declare. Each rule is evaluated in order for every
/// call; a short list is an ordering, a long one is a program.
pub const MAX_GROUP_RULES: usize = 8;

/// Members one rule may put first.
pub const MAX_RULE_TARGETS: usize = 8;

/// The longest turn a rule may test for. The estimate is characters / 4, so
/// this is far beyond any real context window and only bounds a bad value.
pub const MAX_RULE_TOKENS: u32 = 10_000_000;

/// A group as text one machine can hand to another.
///
/// Members are written as `<provider id>/<model>`, never as a local connection
/// id: a connection id is this database's own row, so a shared group naming one
/// would import as a member nobody can serve. On import the provider id is
/// resolved against this machine's connections, and anything unresolvable is
/// reported instead of dropped silently. Accounts and keys never travel with a
/// group — they are this machine's credentials.
fn share_text(state: &GatewayContext, group: &gateway_storage::groups::RouteGroup) -> Value {
    let connections = state.store.provider_connections().unwrap_or_default();
    let tiers: std::collections::HashMap<(String, String), String> = state
        .store
        .route_group_member_tiers(&group.name)
        .unwrap_or_default();
    let members: Vec<Value> = group
        .members
        .iter()
        .filter_map(|(source_id, model, weight)| {
            let connection = connections.iter().find(|entry| &entry.id == source_id)?;
            let mut entry = serde_json::json!({
                "provider": connection.provider_id,
                "model": model,
                "weight": weight,
            });
            // The member's fast mode is behaviour, not a credential: it
            // travels beside the weight, like the group's rules do.
            if let Some(tier) = tiers.get(&(source_id.clone(), model.clone())) {
                entry["tier"] = serde_json::json!(tier);
            }
            Some(entry)
        })
        .collect();
    let provider_of = |source_id: &str| {
        connections
            .iter()
            .find(|connection| connection.id == source_id)
            .map(|connection| connection.provider_id.clone())
    };
    let picked = group.picked.as_ref().and_then(|(source_id, model)| {
        Some(serde_json::json!({
            "provider": provider_of(source_id)?,
            "model": model,
        }))
    });
    // Rules travel by provider/model, like members. A target this machine cannot
    // name is left out rather than shipped as an id the receiver cannot resolve.
    let rules: Vec<Value> = group
        .rules
        .iter()
        .filter_map(|rule| {
            let targets: Vec<Value> = rule
                .targets
                .iter()
                .filter_map(|(source_id, model)| {
                    Some(serde_json::json!({
                        "provider": provider_of(source_id)?,
                        "model": model,
                    }))
                })
                .collect();
            if targets.is_empty() {
                return None;
            }
            Some(serde_json::json!({
                "min_tokens": rule.min_tokens,
                "images": rule.images,
                "effort": rule.effort,
                "agents": rule.agents,
                "targets": targets,
            }))
        })
        .collect();
    serde_json::json!({
        "format": "gateway-next/route-group",
        "version": 1,
        "name": group.name,
        "description": group.description,
        "strategy": group.strategy,
        "members": members,
        // Patterns travel as text: they name providers and model globs, never a
        // connection id, so the receiving machine expands them against its own
        // catalogue.
        "patterns": group.patterns.iter().map(|(pattern, weight)| {
            serde_json::json!({ "pattern": pattern, "weight": weight })
        }).collect::<Vec<_>>(),
        // Nested groups travel by name only. The inner group's own members are
        // deliberately not inlined: importing the outer group must not fork a
        // copy of the inner one, and a machine missing the inner group reports
        // that instead of silently flattening it.
        "nested": group.nested.iter().map(|(nested, weight)| {
            serde_json::json!({ "name": nested, "weight": weight })
        }).collect::<Vec<_>>(),
        // A manual pick, the affinity mode and the rules are behaviour, not
        // credentials: they travel. Accounts and keys do not — they are this
        // machine's own rows and would name nothing on the receiver.
        "picked": picked.unwrap_or(serde_json::Value::Null),
        "affinity": group.affinity,
        "rules": rules,
    })
}

/// One member resolved from `<provider>/<model>` against this machine.
fn resolve_shared_member(
    state: &GatewayContext,
    provider: &str,
    model: &str,
) -> Result<Option<(String, String)>, ApiError> {
    let connections = state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?;
    for connection in connections
        .iter()
        .filter(|entry| entry.provider_id == provider)
    {
        if crate::routes::available_connection(state, &connection.id, model)?.is_some() {
            return Ok(Some((connection.id.clone(), model.to_owned())));
        }
    }
    Ok(None)
}

/// Copy a group under a new name. The copy is independent: editing or deleting
/// one leaves the other alone.
pub async fn copy(
    State(state): State<GatewayContext>,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let target = body
        .as_object()
        .and_then(|object| object.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| valid_name(value))
        .ok_or_else(|| ApiError::new(400, "INVALID_ROUTE_GROUP"))?;
    if state
        .store
        .route_group_exists(target)
        .map_err(ApiError::storage)?
    {
        return Err(ApiError::new(409, "GROUP_NAME_TAKEN"));
    }
    let source = state
        .store
        .route_groups()
        .map_err(ApiError::storage)?
        .into_iter()
        .find(|group| group.name == name)
        .ok_or_else(|| ApiError::new(404, "GROUP_NOT_FOUND"))?;
    state
        .store
        .save_route_group(
            target,
            source.description.as_deref(),
            Some(&source.strategy),
            &source.members,
            now_ms(),
        )
        .map_err(ApiError::storage)?;
    let disabled: Vec<(String, String)> = state
        .store
        .route_group_disabled_members(&name)
        .map_err(ApiError::storage)?
        .into_iter()
        .collect();
    state
        .store
        .replace_route_group_disabled_members(target, &disabled)
        .map_err(ApiError::storage)?;
    // The copy must behave like its source, and a source's shape now includes
    // patterns and nested groups: copying only the concrete members produced a
    // group that looked right and routed less.
    let patterns = state
        .store
        .route_group_patterns(&name)
        .map_err(ApiError::storage)?;
    state
        .store
        .save_route_group_patterns(target, &patterns)
        .map_err(ApiError::storage)?;
    state
        .store
        .save_route_group_nested(target, &source.nested)
        .map_err(ApiError::storage)?;
    // The copy is a local duplicate, so it keeps the request-shaped controls
    // too: a copy of a group held to two accounts must not silently widen to
    // every account.
    state
        .store
        .set_route_group_pick(
            target,
            source
                .picked
                .as_ref()
                .map(|(source_id, model)| (source_id.as_str(), model.as_str())),
        )
        .map_err(ApiError::storage)?;
    state
        .store
        .set_route_group_affinity(target, &source.affinity)
        .map_err(ApiError::storage)?;
    state
        .store
        .save_route_group_accounts(target, &source.accounts)
        .map_err(ApiError::storage)?;
    state
        .store
        .save_route_group_keys(target, &source.keys)
        .map_err(ApiError::storage)?;
    state
        .store
        .save_route_group_rules(target, &source.rules)
        .map_err(ApiError::storage)?;
    let source_tiers: Vec<((String, String), String)> = state
        .store
        .route_group_member_tiers(&name)
        .map_err(ApiError::storage)?
        .into_iter()
        .collect();
    state
        .store
        .replace_route_group_member_tiers(target, &source_tiers)
        .map_err(ApiError::storage)?;
    // The answer names the copy, not the source: the console says "copied to
    // <name>" and the source's name made it look like nothing was created.
    let mut answer = share_text(&state, &source);
    answer["name"] = serde_json::json!(target);
    Ok((StatusCode::CREATED, Json(answer)))
}

/// A group as text, for pasting into another gateway.
pub async fn share(
    State(state): State<GatewayContext>,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let group = state
        .store
        .route_groups()
        .map_err(ApiError::storage)?
        .into_iter()
        .find(|group| group.name == name)
        .ok_or_else(|| ApiError::new(404, "GROUP_NOT_FOUND"))?;
    Ok(Json(share_text(&state, &group)))
}

/// Import a group from text. `replace` overwrites an existing group of the same
/// name; without it a name that is taken is refused, so an import never silently
/// rewrites a group the operator built by hand.
pub async fn import(
    State(state): State<GatewayContext>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let object = body
        .as_object()
        .ok_or_else(|| ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"))?;
    let text = object
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"))?;
    let replace = object
        .get("replace")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let document: Value =
        serde_json::from_str(text).map_err(|_| ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"))?;
    let document = document
        .as_object()
        .ok_or_else(|| ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"))?;
    if document.get("format").and_then(Value::as_str) != Some("gateway-next/route-group") {
        return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"));
    }
    let name = document
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| valid_name(value))
        .ok_or_else(|| ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"))?;
    let strategy = document
        .get("strategy")
        .and_then(Value::as_str)
        .filter(|value| gateway_storage::groups::STRATEGIES.contains(value))
        .unwrap_or("order");
    let description = document
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let exists = state
        .store
        .route_group_exists(name)
        .map_err(ApiError::storage)?;
    if exists && !replace {
        return Err(ApiError::new(409, "GROUP_NAME_TAKEN"));
    }
    if !exists {
        let conflicts = state
            .store
            .route_name_conflicts(name)
            .map_err(ApiError::storage)?;
        if !conflicts.is_empty() {
            return Err(ApiError::new(400, "GROUP_NAME_CONFLICT"));
        }
    }
    let mut members: Vec<(String, String, u32)> = Vec::new();
    let mut tiers: Vec<((String, String), String)> = Vec::new();
    let mut missing: Vec<Value> = Vec::new();
    for entry in document
        .get("members")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let provider = entry.get("provider").and_then(Value::as_str);
        let model = entry.get("model").and_then(Value::as_str);
        let weight = entry
            .get("weight")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .clamp(
                u64::from(gateway_storage::groups::MIN_WEIGHT),
                u64::from(gateway_storage::groups::MAX_WEIGHT),
            ) as u32;
        let (Some(provider), Some(model)) = (provider, model) else {
            missing.push(serde_json::json!({ "provider": provider, "model": model }));
            continue;
        };
        match resolve_shared_member(&state, provider, model)? {
            Some((source_id, model)) => {
                if let Some(tier) = entry
                    .get("tier")
                    .and_then(Value::as_str)
                    .and_then(gateway_domain::ServiceTier::parse)
                    .filter(|tier| *tier != gateway_domain::ServiceTier::Standard)
                {
                    tiers.push(((source_id.clone(), model.clone()), tier.as_str().to_owned()));
                }
                members.push((source_id, model, weight));
            }
            None => missing.push(serde_json::json!({ "provider": provider, "model": model })),
        }
        if members.len() > MAX_GROUP_MEMBERS {
            return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"));
        }
    }
    // Patterns and nested groups are optional in the format so an older share
    // still imports. When present, they are validated exactly as a console save
    // is; a pattern that parses and a nested name that resolves locally.
    let mut patterns: Vec<(String, u32)> = Vec::new();
    if let Some(list) = document.get("patterns").and_then(Value::as_array) {
        if list.len() > MAX_GROUP_PATTERNS {
            return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"));
        }
        for entry in list {
            let raw = entry
                .get("pattern")
                .and_then(Value::as_str)
                .map(str::trim)
                .ok_or_else(|| ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"))?;
            if parse_pattern(raw).is_none() {
                return Err(ApiError::new(400, "INVALID_GROUP_PATTERN"));
            }
            let weight = entry
                .get("weight")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(
                    u64::from(gateway_storage::groups::MIN_WEIGHT),
                    u64::from(gateway_storage::groups::MAX_WEIGHT),
                ) as u32;
            if !patterns.iter().any(|(existing, _)| existing == raw) {
                patterns.push((raw.to_owned(), weight));
            }
        }
    }
    let known: std::collections::HashSet<String> = state
        .store
        .route_groups()
        .map_err(ApiError::storage)?
        .into_iter()
        .map(|group| group.name)
        .collect();
    let mut nested: Vec<(String, u32)> = Vec::new();
    let mut missing_groups: Vec<Value> = Vec::new();
    if let Some(list) = document.get("nested").and_then(Value::as_array) {
        if list.len() > MAX_GROUP_NESTED {
            return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"));
        }
        for entry in list {
            let target = entry.get("name").and_then(Value::as_str).map(str::trim);
            let weight = entry
                .get("weight")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(
                    u64::from(gateway_storage::groups::MIN_WEIGHT),
                    u64::from(gateway_storage::groups::MAX_WEIGHT),
                ) as u32;
            let Some(target) = target.filter(|value| valid_name(value)) else {
                missing_groups.push(serde_json::json!({ "name": entry.get("name") }));
                continue;
            };
            if target == name {
                return Err(ApiError::new(400, "GROUP_NESTING_CYCLE"));
            }
            if !known.contains(target) {
                missing_groups.push(serde_json::json!({ "name": target }));
                continue;
            }
            let mut visited = std::collections::HashSet::new();
            if reaches_group(&state, target, name, 0, &mut visited)? {
                return Err(ApiError::new(400, "GROUP_NESTING_CYCLE"));
            }
            let mut visited = std::collections::HashSet::new();
            if nesting_depth(&state, target, &mut visited)? + 1 > MAX_GROUP_DEPTH {
                return Err(ApiError::new(400, "GROUP_NESTING_TOO_DEEP"));
            }
            if !nested.iter().any(|(existing, _)| existing == target) {
                nested.push((target.to_owned(), weight));
            }
        }
    }
    // Affinity, a manual pick and rules travel with the group; accounts and keys
    // do not, because they name this machine's own rows.
    let affinity = match document.get("affinity") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let value = value
                .as_str()
                .ok_or_else(|| ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"))?;
            if !matches!(value, "off" | "session" | "turn" | "auto" | "strict") {
                return Err(ApiError::new(400, "INVALID_GROUP_AFFINITY"));
            }
            Some(value.to_owned())
        }
    };
    let member_pairs: std::collections::HashSet<(String, String)> = members
        .iter()
        .map(|(source_id, model, _)| (source_id.clone(), model.clone()))
        .collect();
    let picked = match document.get("picked") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let provider = value.get("provider").and_then(Value::as_str);
            let model = value.get("model").and_then(Value::as_str);
            match (provider, model) {
                (Some(provider), Some(model)) => {
                    match resolve_shared_member(&state, provider, model)? {
                        Some(pair) if member_pairs.contains(&pair) => Some(pair),
                        // The pick names a member this machine cannot serve; the
                        // group imports, and the manual pick is reported missing.
                        _ => {
                            missing.push(serde_json::json!({
                                "provider": provider,
                                "model": model,
                                "picked": true,
                            }));
                            None
                        }
                    }
                }
                _ => {
                    return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"));
                }
            }
        }
    };
    let mut rules: Vec<gateway_storage::groups::GroupRule> = Vec::new();
    let mut missing_rules = 0usize;
    if let Some(list) = document.get("rules").and_then(Value::as_array) {
        if list.len() > MAX_GROUP_RULES {
            return Err(ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"));
        }
        for entry in list {
            let entry = entry
                .as_object()
                .ok_or_else(|| ApiError::new(400, "INVALID_ROUTE_GROUP_IMPORT"))?;
            let min_tokens = entry
                .get("min_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(u64::from(MAX_RULE_TOKENS)) as u32;
            let images = entry
                .get("images")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let effort = match entry.get("effort").and_then(Value::as_str) {
                None => None,
                Some(value)
                    if value == "on" || crate::plan_context::effort_rank(value).is_some() =>
                {
                    Some(value.to_owned())
                }
                Some(_) => return Err(ApiError::new(400, "INVALID_GROUP_RULE")),
            };
            let agents: Vec<String> = entry
                .get("agents")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|agent| {
                            !agent.is_empty()
                                && agent.len() <= 64
                                && agent.chars().all(|ch| !ch.is_control())
                        })
                        .map(str::to_lowercase)
                        .collect()
                })
                .unwrap_or_default();
            let mut targets = Vec::new();
            for target in entry
                .get("targets")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let provider = target.get("provider").and_then(Value::as_str);
                let model = target.get("model").and_then(Value::as_str);
                let (Some(provider), Some(model)) = (provider, model) else {
                    continue;
                };
                if let Some(pair) = resolve_shared_member(&state, provider, model)? {
                    if member_pairs.contains(&pair) && !targets.contains(&pair) {
                        targets.push(pair);
                    }
                }
            }
            let rule = gateway_storage::groups::GroupRule {
                min_tokens,
                images,
                effort,
                agents,
                targets,
            };
            if rule.targets.is_empty() {
                missing_rules += 1;
                continue;
            }
            if !rule.has_condition() {
                return Err(ApiError::new(400, "GROUP_RULE_NO_CONDITION"));
            }
            rules.push(rule);
        }
    }
    state
        .store
        .save_route_group(name, description, Some(strategy), &members, now_ms())
        .map_err(ApiError::storage)?;
    if document.get("patterns").is_some() {
        state
            .store
            .save_route_group_patterns(name, &patterns)
            .map_err(ApiError::storage)?;
    }
    if document.get("nested").is_some() {
        state
            .store
            .save_route_group_nested(name, &nested)
            .map_err(ApiError::storage)?;
    }
    if document.get("affinity").is_some() {
        if let Some(affinity) = &affinity {
            state
                .store
                .set_route_group_affinity(name, affinity)
                .map_err(ApiError::storage)?;
        }
    }
    if document.get("picked").is_some() {
        state
            .store
            .set_route_group_pick(
                name,
                picked
                    .as_ref()
                    .map(|(source_id, model)| (source_id.as_str(), model.as_str())),
            )
            .map_err(ApiError::storage)?;
    }
    if document.get("rules").is_some() {
        state
            .store
            .save_route_group_rules(name, &rules)
            .map_err(ApiError::storage)?;
    }
    {
        let present: std::collections::HashSet<(String, String)> = members
            .iter()
            .map(|(source_id, model, _)| (source_id.clone(), model.clone()))
            .collect();
        let present_tiers: Vec<((String, String), String)> = tiers
            .into_iter()
            .filter(|(pair, _)| present.contains(pair))
            .collect();
        state
            .store
            .replace_route_group_member_tiers(name, &present_tiers)
            .map_err(ApiError::storage)?;
    }
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "name": name,
            "members": members.len(),
            "patterns": patterns.len(),
            "nested": nested.len(),
            "rules": rules.len(),
            "missing_rules": missing_rules,
            "picked": picked.is_some(),
            "missing": missing,
            "missing_groups": missing_groups,
            "replaced": exists,
        })),
    ))
}
/// Ceiling for the automatically collected `free` group.
///
/// Higher than the manual cap because this group is populated from the catalogue:
/// a free lane can legitimately expose dozens of models, and the operator asked for
/// all of them. The bound exists only so one misconfigured source cannot make the
/// list unbounded.
/// A single free lane can expose several hundred models (Kilo alone lists 467), so a
/// cap that is merely "larger than one source" starts truncating as soon as a second
/// one is added — and a truncated save silently drops whatever the operator reordered
/// to the end. This ceiling is only there to bound a pathological list.
pub const FREE_GROUP_LIMIT: usize = 2048;

/// Every member the `free` group would collect right now.
///
/// One definition for two callers: the worker that appends to the group, and the
/// console's count of what is eligible. Keeping them separate is how a truncated
/// list can be reported truthfully instead of silently dropping the tail. The
/// operator's explicit removals are excluded here, because they are not wanted
/// back.
///
/// G6: eligibility is read from Provider connections only. A connection must be
/// enabled, approve chat + models, hold a credential (or be the anonymous lane),
/// and expose a model that is free by flag, by name, or because the Provider
/// belongs to the free/charity lane. Legacy `src_...` rows never contribute.
fn free_candidates(state: &GatewayContext) -> Result<Vec<(String, String)>, ApiError> {
    let excluded: std::collections::HashSet<(String, String)> = state
        .store
        .route_group_exclusions("free")
        .map_err(ApiError::storage)?
        .into_iter()
        .collect();
    let mut candidates = Vec::new();
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        let approved = |capability: &str| {
            connection
                .capabilities
                .iter()
                .any(|value| value == capability)
        };
        if !connection.enabled
            || !approved("chat")
            || !approved("models")
            || !crate::routes::connection_has_credential(state, &connection)
        {
            continue;
        }
        let lane = state
            .providers
            .get(&connection.provider_id)
            .map(|provider| provider.group);
        let by_lane = matches!(
            lane,
            Some(gateway_plugin_registry::providers::ProviderGroup::Free)
                | Some(gateway_plugin_registry::providers::ProviderGroup::Charity)
        );
        for model in state
            .store
            .provider_connection_models(&connection.id)
            .map_err(ApiError::storage)?
        {
            if model.status == "deprecated" {
                continue;
            }
            if by_lane || model.free || model.model.to_ascii_lowercase().contains("free") {
                candidates.push((connection.id.clone(), model.model));
            }
        }
    }
    candidates.retain(|member| !excluded.contains(member));
    Ok(candidates)
}

/// Keep the `free` route group in sync with credential-free models.
///
/// The operator asked that anything with `free` in it be collected automatically,
/// including sources added later. This runs after a source is created, re-synced,
/// updated or deleted. It **appends** newly eligible members and preserves the
/// existing order, so manual add/remove/sort keeps working.
///
/// Eligible: a model whose name contains "free" (case-insensitive), or any model
/// on a source whose provider belongs to the free/charity lane. Demo sources are
/// skipped, and the group's own cap still applies.
pub fn sync_free_group(state: &GatewayContext) -> Result<(), ApiError> {
    if !state
        .store
        .route_group_exists("free")
        .map_err(ApiError::storage)?
    {
        return Ok(());
    }
    let stored = state
        .store
        .route_group_members("free")
        .map_err(ApiError::storage)?;
    // Drop members that no longer exist. A sync can replace a connection's model
    // list, and a collected member whose model disappeared then makes the whole
    // group unsavable: the save validates every member, so a stale row silently
    // blocked reordering with `INVALID_ROUTE_GROUP`. Pruning here keeps the group
    // valid. Legacy `src_...` members are not live by construction, so the first
    // run after G6 removes them without reading the old catalogue.
    let mut live: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        if !connection.enabled {
            continue;
        }
        for model in state
            .store
            .provider_connection_models(&connection.id)
            .map_err(ApiError::storage)?
        {
            live.insert((connection.id.clone(), model.model));
        }
    }
    let stored_len = stored.len();
    let existing: Vec<(String, String, u32)> = stored
        .into_iter()
        .filter(|(source_id, model, _)| live.contains(&(source_id.clone(), model.clone())))
        .collect();
    let removed = stored_len - existing.len();
    let existing_set: std::collections::HashSet<(String, String)> = existing
        .iter()
        .map(|(source_id, model, _)| (source_id.clone(), model.clone()))
        .collect();
    let candidates: Vec<(String, String)> = free_candidates(state)?
        .into_iter()
        .filter(|member| !existing_set.contains(member))
        .collect();
    // The automatic group is not capped at the small manual limit: the operator
    // asked for *every* free model to be collected, and truncating at 16 silently
    // dropped the rest. A high ceiling still bounds a pathological source list.
    let room = FREE_GROUP_LIMIT.saturating_sub(existing.len());
    let added = candidates.len().min(room);
    // Pruning alone is a real change: persist it even when there is nothing new to
    // append, otherwise a stale member keeps the group unsavable forever.
    if added == 0 && removed == 0 {
        return Ok(());
    }
    let mut merged = existing;
    // A collected member joins at the default weight. `None` for the strategy is
    // what keeps an operator's chosen strategy across an automatic collection.
    merged.extend(
        candidates
            .into_iter()
            .take(room)
            .map(|(source_id, model)| (source_id, model, 1)),
    );
    state
        .store
        .save_route_group("free", None, None, &merged, now_ms())
        .map_err(ApiError::storage)?;
    Ok(())
}

#[cfg(test)]
mod pattern_tests {
    use super::{glob_matches, parse_pattern};

    #[test]
    fn a_glob_matches_by_run_and_single_character_only() {
        assert!(glob_matches("glm*", "glm-5.3"));
        assert!(glob_matches("*-free", "kilo-auto-free"));
        assert!(glob_matches("glm-?.3", "glm-5.3"));
        assert!(glob_matches("*", "anything"));
        assert!(!glob_matches("glm*", "my-glm-5.3"), "anchored at the start");
        assert!(!glob_matches("glm-?.3", "glm-15.3"));
        assert!(
            !glob_matches("GLM*", "glm-5.3"),
            "case-sensitive on purpose"
        );
    }

    #[test]
    fn a_pattern_names_a_provider_and_an_optional_free_prefix() {
        let pattern = parse_pattern("free:opencode-zen/*").unwrap();
        assert!(pattern.free_only);
        assert_eq!(pattern.provider, "opencode-zen");
        assert_eq!(pattern.glob, "*");
        let any = parse_pattern("*/*").unwrap();
        assert!(!any.free_only);
        assert_eq!(any.provider, "*");
        // Text that cannot name anything is refused, so a typo is not stored as
        // a pattern that silently matches nothing.
        assert!(parse_pattern("no-slash").is_none());
        assert!(parse_pattern("/model").is_none());
        assert!(parse_pattern("provider/").is_none());
        assert!(parse_pattern("provider with space/model").is_none());
        assert!(parse_pattern("").is_none());
    }
}
