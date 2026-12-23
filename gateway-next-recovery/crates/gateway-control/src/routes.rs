//! Explicit model routes: stable aliases pinned to one (source, model) pair.
//!
//! Same-name models on different sources are never auto-picked. An agent that
//! must survive source-id churn uses an alias; routing is always an explicit
//! administrative decision, never a random or weighted fallback.
use crate::{ApiError, GatewayContext};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use gateway_domain::now_ms;
use gateway_storage::ModelRoute;
use serde_json::Value;

fn valid_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 256
        && !alias.contains('@')
        && alias.chars().all(|c| !c.is_whitespace() && !c.is_control())
}

/// One alias as the console reads it: its chain, in the order it will be tried.
///
/// The stored row only knows the primary target; the remaining entries live in a
/// separate table. Returning the chain here is what lets the editor show and
/// reorder what `resolve_route_target` will actually do, instead of showing the
/// first target and silently dropping the rest.
#[derive(serde::Serialize)]
pub struct RouteView {
    pub alias: String,
    pub source_id: String,
    pub model: String,
    pub last_used_at: Option<u64>,
    /// Always at least one entry; `[0]` repeats `source_id`/`model`.
    pub targets: Vec<RouteTargetView>,
}

#[derive(serde::Serialize)]
pub struct RouteTargetView {
    pub source_id: String,
    pub model: String,
}

pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Vec<RouteView>>, ApiError> {
    let routes = state.store.model_routes().map_err(ApiError::storage)?;
    // One query for every fallback, rather than one per alias.
    let mut extras = state
        .store
        .model_route_extra_targets()
        .map_err(ApiError::storage)?;
    let mut views = Vec::with_capacity(routes.len());
    for route in routes {
        let mut targets = vec![RouteTargetView {
            source_id: route.source_id.clone(),
            model: route.model.clone(),
        }];
        for (source_id, model) in extras.remove(&route.alias).unwrap_or_default() {
            targets.push(RouteTargetView { source_id, model });
        }
        views.push(RouteView {
            alias: route.alias,
            source_id: route.source_id,
            model: route.model,
            last_used_at: route.last_used_at,
            targets,
        });
    }
    Ok(Json(views))
}

pub async fn save(
    State(state): State<GatewayContext>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<ModelRoute>), ApiError> {
    let invalid = || ApiError::new(400, "INVALID_MODEL_ROUTE");
    let object = body.as_object().ok_or_else(invalid)?;
    // Two shapes:
    //   {alias, source_id, model}                  single target (unchanged)
    //   {alias, targets: [{source_id, model}, …]}   ordered chain
    //
    // The chain form exists so an alias can keep working when its first target
    // is rate limited. It is strictly opt-in: without `targets` the alias stays
    // pinned to exactly one destination.
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "alias" | "source_id" | "model" | "targets"))
    {
        return Err(invalid());
    }
    let alias = object
        .get("alias")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if !valid_alias(alias) {
        return Err(invalid());
    }
    let mut targets: Vec<(String, String)> = Vec::new();
    if let Some(list) = object.get("targets") {
        let list = list.as_array().ok_or_else(invalid)?;
        if list.is_empty() || list.len() > MAX_ROUTE_TARGETS {
            return Err(invalid());
        }
        for entry in list {
            let entry = entry.as_object().ok_or_else(invalid)?;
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
            if model.is_empty() || model.len() > 256 || model.contains('@') {
                return Err(invalid());
            }
            targets.push((source_id.to_owned(), model.to_owned()));
        }
        // The same destination twice in one chain would make the second entry
        // unreachable and the chain's length misleading.
        let mut seen = std::collections::HashSet::new();
        if targets
            .iter()
            .any(|(source_id, model)| !seen.insert((source_id.clone(), model.clone())))
        {
            return Err(invalid());
        }
    } else {
        let source_id = object
            .get("source_id")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let model = object
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        if model.is_empty() || model.len() > 256 || model.contains('@') {
            return Err(invalid());
        }
        targets.push((source_id.to_owned(), model.to_owned()));
    }
    // Every target must be a live Provider connection, or the chain would
    // advertise a fallback that fails the moment it is reached. Legacy `src_...`
    // ids are refused with 410 rather than quietly re-pointed somewhere else.
    for (source_id, model) in &targets {
        if !source_id.starts_with("pc_") {
            return Err(crate::retirement::legacy_target_error());
        }
        if available_connection(&state, source_id, model)?.is_none() {
            return Err(ApiError::new(400, "INVALID_MODEL_ROUTE"));
        }
    }
    state
        .store
        .save_model_route_chain(alias, &targets)
        .map_err(ApiError::storage)?;
    let (source_id, model) = &targets[0];
    let route = ModelRoute {
        alias: alias.to_owned(),
        source_id: source_id.clone(),
        model: model.clone(),
        last_used_at: None,
    };
    Ok((StatusCode::CREATED, Json(route)))
}

pub async fn delete(
    State(state): State<GatewayContext>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let alias = id;
    if !state
        .store
        .delete_model_route(&alias)
        .map_err(ApiError::storage)?
    {
        return Err(ApiError::new(404, "ROUTE_NOT_FOUND"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// A configured candidate that selection passed over before any outbound attempt.
///
/// Only *configured* candidates are recorded — a group's members and an alias
/// chain's targets. Walking every connection to explain why 900 of them do not
/// serve some model would bury the one line an operator needs.
#[derive(Debug, Clone)]
pub(crate) struct SkipNote {
    pub source_id: String,
    pub account_id: String,
    /// A selection reason (`model_not_offered`) or, once a request has started, an
    /// attempt's stable error code. Owned because the second kind is only known at
    /// runtime.
    pub reason: String,
}

/// Persist the skips a selection produced. Best-effort: the request has already
/// been decided, and an observability write must not change its outcome.
pub(crate) fn record_skips(state: &GatewayContext, request_id: &str, skips: &[SkipNote]) {
    if skips.is_empty() {
        return;
    }
    let rows: Vec<gateway_domain::RequestSkip> = skips
        .iter()
        .enumerate()
        .map(|(position, skip)| gateway_domain::RequestSkip {
            request_id: request_id.to_owned(),
            position: position as u32,
            source_id: skip.source_id.clone(),
            account_id: skip.account_id.clone(),
            reason: skip.reason.to_owned(),
            created_at: now_ms(),
        })
        .collect();
    if let Err(error) = state.store.record_request_skips(&rows) {
        eprintln!("request_skips_persist_failed id={request_id} error={error}");
    }
}

/// The ordered candidates for one request, best first.
///
/// Order, in precedence:
///
/// 1. **explicit `model@pc_...`** — the caller named the destination, so it
///    always wins. The alias for that name is never consulted: an explicit
///    connection must not be silently re-routed elsewhere. An explicit legacy
///    `model@src_...` fails with 410; it is never translated to a connection.
/// 2. **an alias route for the bare name** — authoritative: the upstream model
///    is always `route.model`, so `alias=m → connection=B, model=n` sends `n`
///    even when other connections carry a model literally called `m`.
/// 3. **a route group** of that name — its members, in the strategy's order.
/// 4. **an unambiguous direct match** on exactly one enabled connection that
///    approves chat + models and holds a credential.
/// 5. otherwise: `MODEL_NOT_FOUND`, or `AMBIGUOUS_MODEL` when several
///    connections carry the name and no route pins it.
///
/// A single destination yields one entry. A group yields every callable member in
/// the strategy's order; an alias yields its chain, non-resting members first and
/// resting ones after them by recovery time. This is the list the request path
/// may walk when an attempt fails before any bytes reached the client — it never
/// grows beyond what the operator configured, and the order is exactly the order
/// the console previews.
thread_local! {
    /// The route group the last `plan_targets` call resolved to, when it
    /// resolved to one. Read by `plan_target_tiers` to attach the group's
    /// fast-mode set to each target; cleared on every `plan_targets` call so a
    /// previous request can never leak a name into the next one.
    static GROUP_FOR_TARGET: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

/// The route group the most recent `plan_targets` on this worker resolved to.
/// `None` for an explicit pin, an alias, or a direct model match.
pub(crate) fn planned_group() -> Option<String> {
    GROUP_FOR_TARGET.with(|cell| cell.borrow().clone())
}

/// For each planned target, the member tier the group declared for it: a
/// `Seat`-shaped map keyed by `(connection_id, model)`. An empty map when no
/// group was involved, and a member with no entry is Standard (no field sent).
pub(crate) fn plan_target_tiers(
    state: &GatewayContext,
    group: Option<&str>,
) -> Result<std::collections::HashMap<(String, String), gateway_domain::ServiceTier>, ApiError> {
    let mut out = std::collections::HashMap::new();
    let Some(name) = group else {
        return Ok(out);
    };
    for ((source_id, model), tier) in state
        .store
        .route_group_member_tiers(name)
        .map_err(ApiError::storage)?
    {
        if let Some(parsed) = gateway_domain::ServiceTier::parse(&tier) {
            if parsed != gateway_domain::ServiceTier::Standard {
                out.insert((source_id, model), parsed);
            }
        }
    }
    Ok(out)
}

pub(crate) fn plan_targets(
    state: &GatewayContext,
    requested: &str,
    skips: &mut Vec<SkipNote>,
    ctx: &crate::plan_context::PlanContext,
    pin: Option<&crate::magpie::AccountPin>,
) -> Result<Vec<(gateway_domain::ProviderConnection, String)>, ApiError> {
    // ---- 1. explicit destination -----------------------------------------
    // The explicit form is `model@pc_...`. A model id may itself contain `@`
    // (Cloudflare's `@cf/meta/...`), so only a suffix that names a connection —
    // or the retired `src_`/`legacy` spelling, which keeps its 410 — is a
    // destination. Everything else is the model's own name.
    if let Some((model, destination)) = requested.rsplit_once('@') {
        if destination.starts_with("pc_") {
            let target = explicit_target(state, model, destination)?;
            if pin.is_some_and(|pin| !pin.matches(&target.0)) {
                return Err(crate::magpie::AccountPin::unavailable());
            }
            return Ok(vec![target]);
        }
        if destination.starts_with("src_") {
            return Err(crate::retirement::legacy_target_error());
        }
    }

    // Strip the group marker only after handling explicit connection targets:
    // a catalogued upstream model may literally start with `group/`.
    let requested = requested.strip_prefix("group/").unwrap_or(requested);
    // ---- 2. alias route for the bare name --------------------------------
    if let Some(route) = state
        .store
        .model_route(requested)
        .map_err(ApiError::storage)?
    {
        return plan_route_target(state, &route, skips, pin);
    }

    // ---- 2b. route group ------------------------------------------------
    // Placed after the alias check and before the direct match on purpose. A real
    // model name must win over a group of the same name, otherwise adding a
    // model could silently capture traffic that used to reach a group — or the
    // reverse. The save path also refuses a name that collides, so this ordering
    // is a second line of defence rather than the only one.
    if let Some(group) = plan_group_targets(state, requested, skips, ctx, pin)? {
        GROUP_FOR_TARGET.with(|cell| *cell.borrow_mut() = Some(requested.to_owned()));
        return Ok(group);
    }

    // ---- 3./4. direct match, or ambiguity without a pin ------------------
    let mut candidates = Vec::new();
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        if pin.is_some_and(|pin| !pin.matches(&connection)) {
            continue;
        }
        if let Some(connection) = available_connection(state, &connection.id, requested)? {
            if pin.is_none_or(|pin| pin.matches(&connection)) {
                candidates.push(connection);
            }
        }
    }
    match candidates.len() {
        1 => Ok(vec![(candidates.remove(0), requested.to_owned())]),
        _ if pin.is_some() => Err(crate::magpie::AccountPin::unavailable()),
        0 => Err(ApiError::new(404, "MODEL_NOT_FOUND")),
        _ => Err(ApiError::new(409, "AMBIGUOUS_MODEL")),
    }
}

/// An explicit `model@pc_...` names its destination, so it never falls through to
/// a group or another connection.
fn explicit_target(
    state: &GatewayContext,
    model: &str,
    source_id: &str,
) -> Result<(gateway_domain::ProviderConnection, String), ApiError> {
    if !source_id.starts_with("pc_") {
        return Err(crate::retirement::legacy_target_error());
    }
    // A connection id is deliberately distinct from a source id. An `@pc_...`
    // that does not resolve is an error, never a silent fall-through.
    let connection = state
        .store
        .provider_connection(source_id)
        .map_err(ApiError::storage)?
        .ok_or_else(|| ApiError::new(404, "CONNECTION_NOT_FOUND"))?;
    if !connection.enabled {
        return Err(ApiError::new(404, "CONNECTION_DISABLED"));
    }
    if !connection
        .capabilities
        .iter()
        .any(|capability| capability == "chat")
    {
        return Err(ApiError::new(403, "CAPABILITY_NOT_APPROVED"));
    }
    if connection.implementation_kind == "package" {
        crate::packages::connection_package(state, &connection)?;
    }
    if !connection_has_credential(state, &connection) {
        return Err(ApiError::new(422, "CONNECTION_CREDENTIAL_MISSING"));
    }
    let models = state
        .store
        .provider_connection_models(&connection.id)
        .map_err(ApiError::storage)?;
    if !models.iter().any(|entry| entry.model == model) {
        return Err(ApiError::new(404, "MODEL_NOT_FOUND"));
    }
    Ok((connection, model.to_owned()))
}

/// Turn a configured route into a concrete target, recording usage. A route
/// whose target is disabled or has lost its model must fail loudly: silently
/// rerouting a pinned alias would break the agent's stability guarantee.
/// How many fallback targets one alias may carry. A cap keeps a single client
/// call from turning into an unbounded series of upstream attempts.
pub const MAX_ROUTE_TARGETS: usize = 8;

/// Whether the connection can present a credential right now.
///
/// A connection whose auth kind requires a credential but has neither an account
/// reference nor a stored secret cannot serve a call. Advertising it (or selecting
/// it for a bare model) guaranteed an upstream 401/422, so it is excluded here.
/// `none` is the anonymous lane and is exempt.
pub(crate) fn connection_has_credential(
    state: &GatewayContext,
    connection: &gateway_domain::ProviderConnection,
) -> bool {
    if connection.auth_kind == "none" {
        return true;
    }
    if connection.credential_ref.is_some() {
        return true;
    }
    state
        .store
        .provider_connection_secret(&connection.id)
        .ok()
        .flatten()
        .is_some()
}

pub(crate) fn package_is_routable(
    state: &GatewayContext,
    connection: &gateway_domain::ProviderConnection,
) -> Result<bool, ApiError> {
    if connection.implementation_kind != "package" {
        return Ok(true);
    }
    match crate::packages::connection_package(state, connection) {
        Ok(_) => Ok(true),
        Err(error)
            if matches!(
                error.body.error.code.as_str(),
                "PACKAGE_DISABLED" | "PACKAGE_NOT_INSTALLED"
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn available_connection(
    state: &GatewayContext,
    connection_id: &str,
    model: &str,
) -> Result<Option<gateway_domain::ProviderConnection>, ApiError> {
    let Some(connection) = state
        .store
        .provider_connection(connection_id)
        .map_err(ApiError::storage)?
    else {
        return Ok(None);
    };
    let approved = |capability: &str| {
        connection
            .capabilities
            .iter()
            .any(|approved| approved == capability)
    };
    if !connection.enabled
        || !approved("chat")
        || !approved("models")
        || !connection_has_credential(state, &connection)
        || !package_is_routable(state, &connection)?
    {
        return Ok(None);
    }
    let serves = state
        .store
        .provider_connection_models(connection_id)
        .map_err(ApiError::storage)?
        .iter()
        .any(|entry| entry.model == model);
    Ok(serves.then_some(connection))
}

/// How long a conversation stays on the member that answered it. A hold older
/// than this is free to route afresh; the vendor's prompt cache is not worth
/// keeping forever.
pub(crate) const AFFINITY_TTL_MS: u64 = 12 * 60 * 60 * 1000;

/// The warm window the `auto` affinity mode keeps a conversation on its
/// member: while the hold is this fresh, the vendor's prompt cache is still
/// worth keeping, so the conversation stays put. A hold older than this is
/// free to route afresh. Always held within one turn (`within_turn`), matching
/// magpie's `auto` semantics: "keep the conversation while the cached content
/// is still worth keeping; a turn always keeps it".
pub(crate) const AFFINITY_AUTO_WARM_MS: u64 = 30 * 60 * 1000;

/// A stored group after the request-shaped filters: the keys allowed to call it,
/// the accounts it may use, a manual pick, and the members matching rules put
/// first. `shape` keeps the rest of the controls for the plan response.
pub(crate) struct ResolvedGroup {
    pub(crate) shape: crate::groups::GroupShape,
    pub(crate) members: Vec<(String, String, u32)>,
    pub(crate) pinned: Vec<(String, String)>,
}

/// Whether a rule matches this turn. Its conditions are ANDed; a rule with no
/// condition never matches (the save path refuses to store one).
pub(crate) fn rule_matches(
    rule: &gateway_storage::groups::GroupRule,
    ctx: &crate::plan_context::PlanContext,
) -> bool {
    if rule.min_tokens > 0 && ctx.estimated_tokens < rule.min_tokens {
        return false;
    }
    if rule.images && !ctx.has_image {
        return false;
    }
    if let Some(required) = rule.effort.as_deref() {
        let Some(actual) = ctx
            .effort
            .as_deref()
            .and_then(crate::plan_context::effort_rank)
        else {
            // A turn that states no level is neither "on" nor at any level.
            return false;
        };
        let required_rank = if required == "on" {
            1
        } else {
            match crate::plan_context::effort_rank(required) {
                Some(rank) => rank,
                None => return false,
            }
        };
        // `on` means any reasoning at all; a level means at least that level.
        if required == "on" {
            if actual == 0 {
                return false;
            }
        } else if actual < required_rank {
            return false;
        }
    }
    if !rule.agents.is_empty() {
        let Some(agent) = ctx.agent.as_deref() else {
            return false;
        };
        if !rule
            .agents
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(agent))
        {
            return false;
        }
    }
    !rule.targets.is_empty()
}

/// Resolve one stored group for a request: key binding, account scope, manual
/// pick, and rule targets that go first.
///
/// `None` when the name is not a stored group, so the caller can fall through to
/// a found group or a direct model.
pub(crate) fn resolve_stored_group(
    state: &GatewayContext,
    name: &str,
    ctx: &crate::plan_context::PlanContext,
) -> Result<Option<ResolvedGroup>, ApiError> {
    if state
        .store
        .route_group_strategy(name)
        .map_err(ApiError::storage)?
        .is_none()
    {
        return Ok(None);
    }
    let shape = crate::groups::stored_group_shape(state, name)?;
    // A group bound to gateway keys is theirs alone. An admin/local call (no
    // key) is never barred; nothing upstream is asked for a barred one.
    if !shape.keys.is_empty() {
        if let Some(key_id) = ctx.key_id.as_deref() {
            if !shape.keys.iter().any(|allowed| allowed == key_id) {
                return Err(ApiError::new(403, "GROUP_KEY_DENIED"));
            }
        }
    }
    let mut members = shape.members.clone();
    if !shape.accounts.is_empty() {
        members
            .retain(|(source_id, _, _)| shape.accounts.iter().any(|allowed| allowed == source_id));
        if members.is_empty() {
            // The group is held to accounts none of its current members use.
            // Saying "unavailable" would hide the configured reason.
            return Err(ApiError::new(409, "GROUP_ACCOUNTS_NONE"));
        }
    }
    if shape.strategy == "manual" {
        let Some((source_id, model)) = shape.picked.clone() else {
            return Err(ApiError::new(409, "GROUP_PICKED_MISSING"));
        };
        let only: Vec<(String, String, u32)> = members
            .iter()
            .filter(|(source, entry, _)| source == &source_id && entry == &model)
            .cloned()
            .collect();
        if only.is_empty() {
            return Err(ApiError::new(409, "GROUP_PICKED_MISSING"));
        }
        return Ok(Some(ResolvedGroup {
            shape,
            members: only,
            pinned: Vec::new(),
        }));
    }
    let mut pinned: Vec<(String, String)> = Vec::new();
    let matching: Vec<&gateway_storage::groups::GroupRule> = shape
        .rules
        .iter()
        .filter(|rule| rule_matches(rule, ctx))
        .collect();
    let cooling = if matching.is_empty() {
        None
    } else {
        Some(
            state
                .store
                .live_connection_cooldowns(now_ms())
                .map_err(ApiError::storage)?,
        )
    };
    for rule in matching {
        for (source_id, model) in &rule.targets {
            if !members
                .iter()
                .any(|(source, entry, _)| source == source_id && entry == model)
            {
                continue;
            }
            if pinned
                .iter()
                .any(|(source, entry)| source == source_id && entry == model)
            {
                continue;
            }
            // A resting member is not put first by a rule; it joins the group's
            // normal order and is demoted by the strategy like any other.
            let resting = cooling
                .as_ref()
                .is_some_and(|cooling| cooling.contains_key(&(source_id.clone(), model.clone())));
            if !resting {
                pinned.push((source_id.clone(), model.clone()));
            }
        }
    }
    Ok(Some(ResolvedGroup {
        shape,
        members,
        pinned,
    }))
}

/// The member a conversation is currently held to, when the hold is fresh and
/// that member can still serve. `strict` refuses to move even when it cannot;
/// `session` lets the request route afresh; `auto` keeps the conversation while
/// the vendor's cached content is still worth keeping (a warm window) and
/// always keeps it within one turn; `turn` only keeps a conversation within
/// one turn (the agent sending tool results back after an assistant call). A
/// request that is the user's own words again begins a new turn: `turn` and
/// `auto` past its warm window route afresh, so the hold is released; the hold
/// is still stored so the tool loop can read it.
pub(crate) fn affinity_hold(
    state: &GatewayContext,
    name: &str,
    affinity: &str,
    members: &[(String, String, u32)],
    session: Option<&str>,
    now: u64,
    within_turn: bool,
) -> Result<Option<(String, String)>, ApiError> {
    if affinity == "off" {
        return Ok(None);
    }
    let Some(session) = session else {
        return Ok(None);
    };
    let Some((source_id, model, at)) = state
        .store
        .conversation_affinity(name, session)
        .map_err(ApiError::storage)?
    else {
        return Ok(None);
    };
    if affinity == "turn" && !within_turn {
        return Ok(None);
    }
    // `auto` keeps a conversation while its hold is warm enough that the
    // vendor's prompt cache is still worth keeping; a turn always holds it.
    if affinity == "auto" && !within_turn && now.saturating_sub(at) > AFFINITY_AUTO_WARM_MS {
        return Ok(None);
    }
    if now.saturating_sub(at) > AFFINITY_TTL_MS {
        return Ok(None);
    }
    let present = members
        .iter()
        .any(|(source, entry, _)| source == &source_id && entry == &model);
    if !present {
        if affinity == "strict" {
            return Err(ApiError::new(409, "GROUP_AFFINITY_STRICT"));
        }
        return Ok(None);
    }
    if affinity != "strict"
        && state
            .store
            .live_connection_cooldowns(now)
            .map_err(ApiError::storage)?
            .contains_key(&(source_id.clone(), model.clone()))
    {
        // A member that just refused this conversation is not kept: the whole
        // point of the hold is a cache that can still be read.
        return Ok(None);
    }
    Ok(Some((source_id, model)))
}

/// Resolve a group name to its ordered members.
///
/// Returns `Ok(None)` when the name is not a group at all, so the caller can fall
/// through to a direct match. An existing but empty group is an error, not a
/// miss: the operator created it and expects calls to reach it, so silently
/// treating `auto` as "some model called auto" would hide the real problem.
fn plan_group_targets(
    state: &GatewayContext,
    name: &str,
    skips: &mut Vec<SkipNote>,
    ctx: &crate::plan_context::PlanContext,
    pin: Option<&crate::magpie::AccountPin>,
) -> Result<Option<Vec<(gateway_domain::ProviderConnection, String)>>, ApiError> {
    let resolved = match resolve_stored_group(state, name, ctx)? {
        Some(resolved) => resolved,
        None => {
            // A found group is computed, not stored. Only the `auto-` prefix can
            // name one, so an ordinary unknown model never pays for the scan.
            if !name.starts_with("auto-") {
                return Ok(None);
            }
            let Some(members) = crate::groups::found_group_members(state, name)? else {
                return Ok(None);
            };
            ResolvedGroup {
                shape: crate::groups::GroupShape {
                    strategy: "order".to_owned(),
                    members: members.clone(),
                    pattern_declared: false,
                    picked: None,
                    affinity: "off".to_owned(),
                    accounts: Vec::new(),
                    keys: Vec::new(),
                    rules: Vec::new(),
                },
                members,
                pinned: Vec::new(),
            }
        }
    };
    let shape = &resolved.shape;
    // A switched-off group exists but is refused: silently routing to a model of
    // the same name would send traffic somewhere the operator turned off.
    match state
        .store
        .route_group_enabled(name)
        .map_err(ApiError::storage)?
    {
        Some(false) => return Err(ApiError::new(409, "GROUP_DISABLED")),
        Some(true) => {}
        None => {}
    }
    if resolved.members.is_empty() {
        // A group that only holds patterns matching nothing right now is not an
        // empty group: it is a group waiting for a model. Saying GROUP_EMPTY
        // would read as "add members", which the operator already did.
        if shape.pattern_declared {
            return Err(ApiError::new(409, "GROUP_PATTERN_NO_MATCH"));
        }
        return Err(ApiError::new(409, "GROUP_EMPTY"));
    }
    // A group that still names an old source is a retired configuration, not a
    // group with one unavailable member. Fail loudly: skipping the row would
    // silently reroute calls the operator thought were pinned.
    if resolved
        .members
        .iter()
        .any(|(source_id, _, _)| !source_id.starts_with("pc_"))
    {
        return Err(crate::retirement::legacy_target_error());
    }
    let now = now_ms();
    if let Some(pin) = pin {
        let paused = state
            .store
            .route_group_disabled_members(name)
            .map_err(ApiError::storage)?;
        let mut matching = Vec::new();
        for (id, model, _) in &resolved.members {
            if paused.contains(&(id.clone(), model.clone())) {
                continue;
            }
            if let Some(connection) = available_connection(state, id, model)? {
                if pin.matches(&connection) {
                    matching.push((connection, model.clone()));
                }
            }
        }
        let order = single_pinned_target(matching)?;
        // A one-off pin cannot move a strict hold or write a new session hold.
        if shape.affinity == "strict" {
            let hold = affinity_hold(
                state,
                name,
                &shape.affinity,
                &resolved.members,
                ctx.session.as_deref(),
                now,
                ctx.within_turn,
            )?;
            if hold.is_some_and(|(id, model)| id != order[0].0.id || model != order[0].1) {
                return Err(ApiError::new(409, "GROUP_AFFINITY_STRICT"));
            }
        }
        return Ok(Some(order));
    }
    let mut pinned = resolved.pinned;
    let affinity_on = shape.affinity != "off";
    // A conversation stays on the member that answered it while that member can
    // still serve; `strict` refuses to move even then, and says which group.
    let hold = affinity_hold(
        state,
        name,
        &shape.affinity,
        &resolved.members,
        ctx.session.as_deref(),
        now,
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
    let (order, _strategy_fallback) = plan_group(
        state,
        name,
        &shape.strategy,
        &resolved.members,
        &pinned,
        skips,
    )?;
    if order.is_empty() {
        // Every member is gone or disabled. Reporting the count keeps the
        // operator from hunting: "7 members, none usable" is a different fix
        // from "the group is empty".
        eprintln!(
            "route_group_unavailable group={name:?} members={}",
            resolved.members.len()
        );
        return Err(ApiError::new(409, "GROUP_UNAVAILABLE"));
    }
    // Strict means what it says: if the conversation's member cannot take the
    // request, the error goes back instead of another member taking over.
    if let Some((source_id, model)) = &strict_hold {
        let stayed = order
            .first()
            .is_some_and(|(connection, entry)| &connection.id == source_id && entry == model);
        if !stayed {
            return Err(ApiError::new(409, "GROUP_AFFINITY_STRICT"));
        }
    }
    // Remember the member this conversation was routed to. Written only after a
    // plan exists, so a request that never left the gateway does not move the
    // hold; a later attempt that fails over does not move it either, keeping the
    // cache on the member the router preferred for this conversation.
    if let (Some(session), true) = (ctx.session.as_deref(), affinity_on) {
        if let Some((connection, model)) = order.first() {
            state
                .store
                .set_conversation_affinity(name, session, &connection.id, model, now)
                .map_err(ApiError::storage)?;
            let _ = state
                .store
                .prune_conversation_affinity(now.saturating_sub(AFFINITY_TTL_MS));
        }
    }
    Ok(Some(order))
}

/// Order a group's callable members and return them with the connection each
/// one resolves to.
///
/// Shared by the request path and the console's plan preview. A second
/// implementation would drift, and the console would then show an order the
/// gateway does not use — which is worse than showing nothing, because it looks
/// authoritative.
///
/// Only members that can serve right now take part. A disabled connection or one
/// that lost the model is not a candidate at all: it would fail the moment it was
/// reached. A cooling member *is* a candidate, ordered last, so a group whose
/// members are all cooling still answers instead of reporting an outage.
/// The ordered members a group would try, plus why a plugin strategy could not
/// be used — the order is the listed one then, and the console has to say so.
pub(crate) type PlannedGroup = (
    Vec<(gateway_domain::ProviderConnection, String)>,
    Option<String>,
);

pub(crate) fn plan_group(
    state: &GatewayContext,
    name: &str,
    strategy: &str,
    members: &[(String, String, u32)],
    pinned: &[(String, String)],
    skips: &mut Vec<SkipNote>,
) -> Result<PlannedGroup, ApiError> {
    // A group names either a built-in strategy or a plugin one: `<package short
    // name>/<strategy>`, the spelling magpie's routing picker uses. An unknown
    // single word keeps the long-standing behaviour (the listed order).
    let builtin = crate::routing::Strategy::parse(strategy);
    let now = now_ms();
    let cooldowns = state
        .store
        .live_connection_cooldowns(now)
        .map_err(ApiError::storage)?;
    let last_used = if builtin == Some(crate::routing::Strategy::Rotate) {
        state
            .store
            .last_used_by_connection()
            .map_err(ApiError::storage)?
    } else {
        std::collections::HashMap::new()
    };
    // Everything the per-member check needs, loaded in three queries instead of
    // three *per member*. A `free` group may hold 2048 members, and this runs on
    // the request path: asking per member cost ~110 ms per call at that size,
    // which is more than the upstream round trip it was choosing between.
    let candidates = load_candidates(state)?;
    let paused = state
        .store
        .route_group_disabled_members(name)
        .map_err(ApiError::storage)?;
    let mut seats = Vec::with_capacity(members.len());
    let mut connections = Vec::with_capacity(members.len());
    // `fast` and `usage` read this gateway's own recent traffic: decayed speed
    // samples and decayed token totals, both over the last hour with a 20 minute
    // / one hour half-life. Loaded once per plan, never per member.
    //
    // A plugin strategy (`<package>/<name>`) sees the same seats a built-in
    // does, so it gets the same usage and pace figures: the reference weighs
    // plugin strategies by what the seats served (`tokens`) exactly as its
    // built-ins are. `speed` stays built-in-only for now (the reference has no
    // `speed` seat field; its `fast` is the router's own).
    const SPEED_WINDOW_MS: u64 = 60 * 60 * 1000;
    const SPEED_HALF_LIFE_MS: u64 = 20 * 60 * 1000;
    const USAGE_WINDOW_MS: u64 = 60 * 60 * 1000;
    const USAGE_HALF_LIFE_MS: u64 = 60 * 60 * 1000;
    let plugin_strategy = crate::strategies::is_plugin_strategy(strategy);
    let speed_map: std::collections::HashMap<
        (String, String),
        gateway_storage::requests::SpeedSample,
    > = if builtin == Some(crate::routing::Strategy::Fast) {
        state
            .store
            .speed_samples(now, SPEED_WINDOW_MS, SPEED_HALF_LIFE_MS)
            .map_err(ApiError::storage)?
            .into_iter()
            .map(|sample| ((sample.source_id.clone(), sample.model.clone()), sample))
            .collect()
    } else {
        std::collections::HashMap::new()
    };
    // `usage` (least used) and the `tokens` seat figure share one query: a
    // plugin strategy reads `tokens` for the same reason the built-in `usage`
    // reads the weight.
    let usage_map: std::collections::HashMap<(String, String), f64> =
        if builtin == Some(crate::routing::Strategy::Usage) || plugin_strategy {
            state
                .store
                .usage_weights(now, USAGE_WINDOW_MS, USAGE_HALF_LIFE_MS)
                .map_err(ApiError::storage)?
                .into_iter()
                .map(|weight| ((weight.source_id, weight.model), weight.weight))
                .collect()
        } else {
            std::collections::HashMap::new()
        };
    // `pace` is read per seat from the allowance reading (a cached lookup, no
    // query); a plugin strategy sees it too so `pace` is the same number the
    // built-in `pace` uses.
    let needs_pace = builtin == Some(crate::routing::Strategy::Pace) || plugin_strategy;
    for (source_id, model, weight) in members {
        if paused.contains(&(source_id.clone(), model.clone())) {
            continue;
        }
        let Some(connection) = candidates.available(source_id, model) else {
            skips.push(SkipNote {
                source_id: source_id.clone(),
                account_id: candidates
                    .connections
                    .get(source_id)
                    .and_then(|connection| connection.credential_ref.clone())
                    .unwrap_or_default(),
                reason: candidates.unavailable_reason(source_id, model).to_owned(),
            });
            continue;
        };
        // A report is about the model at the vendor; the seat is one account of
        // that vendor. Per-account reports are collapsed to the model here —
        // honest for our "one connection = one account" model, and a report the
        // gateway never received stays unknown.
        let busy = crate::metrics::busy_threshold() > 0
            && state
                .metrics
                .load_of(model, now)
                .is_some_and(|percent| percent > crate::metrics::busy_threshold());
        seats.push(crate::routing::Seat {
            connection_id: source_id.clone(),
            model: model.clone(),
            weight: (*weight).max(1),
            busy,
            // A plugin strategy distinguishes a subscription from a key; the
            // account reference is the only honest signal for that.
            account: connection.credential_ref.clone(),
            // 0..100 used, from the reading when there is one. A spent reading is
            // 100; an unknown one is `None`, not 0.
            used_percent: state.allowances.get(source_id).and_then(|reading| {
                if reading.spent {
                    Some(100.0)
                } else {
                    reading
                        .left_share
                        .map(|left| ((1.0 - left) * 100.0).clamp(0.0, 100.0))
                }
            }),
            allowance: builtin
                .filter(|strategy| strategy.uses_allowance())
                .and_then(|_| state.allowances.get(source_id)),
            last_used_at: last_used.get(source_id).copied(),
            cooling_until: cooldowns
                .get(&(source_id.clone(), model.clone()))
                .map(|(until, _)| *until),
            // Priced only for `cheap`: `input + output` per million tokens, US$.
            // An output price missing means the comparison is on input alone
            // and the console's cost view already calls that a floor.
            price: if builtin == Some(crate::routing::Strategy::Cheap) {
                crate::prices::priced_for(state, source_id, model)
                    .map(|(price, _)| price.base.input + price.base.output.unwrap_or(0.0))
            } else {
                None
            },
            speed: speed_map
                .get(&(source_id.clone(), model.clone()))
                .map(|sample| crate::routing::Speed {
                    ttft_ms: sample.ttft_ms,
                    decode_tps: sample.decode_tps,
                }),
            used_weight: usage_map.get(&(source_id.clone(), model.clone())).copied(),
            // `pace`: share left per hour until the soonest deadline of the
            // allowance reading; read only when the strategy asks for it
            // (the built-in `pace`, or a plugin strategy, which the reference
            // weighs the same way).
            pace: if needs_pace {
                state
                    .allowances
                    .get(source_id)
                    .and_then(|reading| reading.pace_per_hour(now))
            } else {
                None
            },
        });
        connections.push((connection, model.clone()));
    }
    // `weighted` continues its round and `fast` counts its probes from the
    // same per-group counter; every other strategy orders from a fixed point.
    let cursor = if matches!(
        builtin,
        Some(crate::routing::Strategy::Weighted) | Some(crate::routing::Strategy::Fast)
    ) {
        state.routing_cursor(name)
    } else {
        0
    };
    // A plugin strategy orders the seats it was given; the demotion that follows
    // is the same one every built-in gets, so a resting or busy member goes last
    // whatever the plugin says. A failure falls back to the listed order and the
    // reason travels to the console instead of being swallowed.
    let (order, fallback) = match builtin {
        Some(builtin) => (crate::routing::arrange(builtin, &seats, cursor, now), None),
        None if crate::strategies::is_plugin_strategy(strategy) => {
            match crate::strategies::run(state, strategy, name, &seats, now) {
                Ok(order) => (crate::routing::demote(order, &seats, now), None),
                Err(why) => {
                    eprintln!(
                        "strategy_fallback group={name:?} strategy={strategy:?} reason={why}"
                    );
                    ((0..seats.len()).collect(), Some(why))
                }
            }
        }
        None => ((0..seats.len()).collect(), None),
    };
    // Members a rule (or a held conversation, or a manual pick) puts first keep
    // that place ahead of the strategy's order. They are still only seats that
    // can serve right now; a missing one was never added to `connections`.
    let mut ordered: Vec<usize> = Vec::with_capacity(order.len() + pinned.len());
    for (source_id, model) in pinned {
        if let Some(index) = connections
            .iter()
            .position(|(connection, entry)| &connection.id == source_id && entry == model)
        {
            if !ordered.contains(&index) {
                ordered.push(index);
            }
        }
    }
    for index in order {
        if !ordered.contains(&index) {
            ordered.push(index);
        }
    }
    Ok((
        ordered
            .into_iter()
            .map(|index| connections[index].clone())
            .collect(),
        fallback,
    ))
}

/// Every connection's routability, resolved once.
///
/// The same predicate `available_connection` applies, but over data loaded in
/// bulk. Kept next to it so the two cannot answer differently: a member that
/// `available_connection` accepts must be accepted here, and vice versa.
struct Candidates {
    connections: std::collections::HashMap<String, gateway_domain::ProviderConnection>,
    models: std::collections::HashMap<String, std::collections::HashSet<String>>,
    with_secret: std::collections::HashSet<String>,
    blocked_packages: std::collections::HashSet<String>,
}

impl Candidates {
    fn available(
        &self,
        connection_id: &str,
        model: &str,
    ) -> Option<gateway_domain::ProviderConnection> {
        let connection = self.connections.get(connection_id)?;
        let approved = |capability: &str| {
            connection
                .capabilities
                .iter()
                .any(|approved| approved == capability)
        };
        if !connection.enabled
            || !approved("chat")
            || !approved("models")
            || self.blocked_packages.contains(connection_id)
        {
            return None;
        }
        let has_credential = connection.auth_kind == "none"
            || connection.credential_ref.is_some()
            || self.with_secret.contains(&connection.id);
        if !has_credential {
            return None;
        }
        self.models
            .get(connection_id)
            .is_some_and(|served| served.contains(model))
            .then(|| connection.clone())
    }

    /// Why `available` refused this pair. Kept beside it so the two can never
    /// disagree: a member excluded by `available` has a reason here, and a member
    /// accepted there is never reported as skipped.
    fn unavailable_reason(&self, connection_id: &str, model: &str) -> &'static str {
        let Some(connection) = self.connections.get(connection_id) else {
            return "connection_missing";
        };
        if !connection.enabled {
            return "connection_disabled";
        }
        let approved = |capability: &str| {
            connection
                .capabilities
                .iter()
                .any(|approved| approved == capability)
        };
        if !approved("chat") || !approved("models") {
            return "capability_not_approved";
        }
        let has_credential = connection.auth_kind == "none"
            || connection.credential_ref.is_some()
            || self.with_secret.contains(&connection.id);
        if !has_credential {
            return "credential_missing";
        }
        if self.blocked_packages.contains(connection_id) {
            return "package_unavailable";
        }
        if !self
            .models
            .get(connection_id)
            .is_some_and(|served| served.contains(model))
        {
            return "model_not_offered";
        }
        "unknown"
    }
}

fn load_candidates(state: &GatewayContext) -> Result<Candidates, ApiError> {
    let mut connections = std::collections::HashMap::new();
    for connection in state
        .store
        .provider_connections()
        .map_err(ApiError::storage)?
    {
        connections.insert(connection.id.clone(), connection);
    }
    let mut models: std::collections::HashMap<String, std::collections::HashSet<String>> =
        std::collections::HashMap::new();
    for (connection_id, catalogue) in state
        .store
        .provider_connection_models_all()
        .map_err(ApiError::storage)?
    {
        models
            .entry(connection_id)
            .or_default()
            .extend(catalogue.into_iter().map(|entry| entry.model));
    }
    // Read installed identities in bulk; a large group may contain many models
    // from the same package, and a per-member lookup would repeat that work.
    let mut blocked_packages = std::collections::HashSet::new();
    if connections
        .values()
        .any(|conn| conn.implementation_kind == "package")
    {
        let installed = state
            .store
            .installed_packages()
            .map_err(ApiError::storage)?;
        let available: std::collections::HashSet<_> = installed
            .iter()
            .filter(|package| package.disabled_at.is_none())
            .map(|package| (package.package.as_str(), package.version.as_str()))
            .collect();
        for connection in connections
            .values()
            .filter(|conn| conn.implementation_kind == "package")
        {
            let identity = (
                connection.package_name.as_deref().unwrap_or_default(),
                connection.package_version.as_deref().unwrap_or_default(),
            );
            if !available.contains(&identity) {
                blocked_packages.insert(connection.id.clone());
            }
        }
    }
    Ok(Candidates {
        connections,
        models,
        blocked_packages,
        with_secret: state
            .store
            .connections_with_secret()
            .map_err(ApiError::storage)?,
    })
}

/// Resolve an alias to its ordered, available targets.
///
/// The primary target is tried first. If it is unavailable — disabled, or it
/// lost the model — the chain's remaining entries are tried in order.
///
/// A member resting after an account-shaped failure (a 429, an exhausted quota)
/// is moved behind the others for the duration of its cooldown. That is the same
/// rule a group applies: the chain does not drop the member, so an alias whose
/// every target is resting still answers, but a request does not keep hammering
/// the one that just refused it.
///
/// A target that is configured but momentarily unavailable is *not* silently
/// dropped: availability is a configuration question, and a chain must not change
/// destination for a transient reason — but it is recorded, and the request still
/// tries whatever else the operator configured.
/// A pin is a single destination, not a filter that permits another attempt.
fn single_pinned_target(
    targets: Vec<(gateway_domain::ProviderConnection, String)>,
) -> Result<Vec<(gateway_domain::ProviderConnection, String)>, ApiError> {
    if targets.len() == 1 {
        Ok(targets)
    } else {
        Err(crate::magpie::AccountPin::unavailable())
    }
}

fn plan_route_target(
    state: &GatewayContext,
    route: &gateway_storage::ModelRoute,
    skips: &mut Vec<SkipNote>,
    pin: Option<&crate::magpie::AccountPin>,
) -> Result<Vec<(gateway_domain::ProviderConnection, String)>, ApiError> {
    let chain = state
        .store
        .model_route_chain(&route.alias)
        .map_err(ApiError::storage)?;
    // A route read outside `model_route_chain` (or a chain deleted concurrently)
    // still resolves through its own row.
    let chain = if chain.is_empty() {
        vec![route.clone()]
    } else {
        chain
    };
    // A chain with any retired target fails as a whole. Silently dropping the
    // stale fallback would change the destination set without telling anyone.
    if chain
        .iter()
        .any(|target| !target.source_id.starts_with("pc_"))
    {
        return Err(crate::retirement::legacy_target_error());
    }
    if let Some(pin) = pin {
        let mut matching = Vec::new();
        for target in &chain {
            if let Some(connection) = available_connection(state, &target.source_id, &target.model)?
            {
                if pin.matches(&connection) {
                    matching.push((connection, target.model.clone()));
                }
            }
        }
        let target = single_pinned_target(matching)?;
        state
            .store
            .touch_model_route(&route.alias)
            .map_err(ApiError::storage)?;
        return Ok(target);
    }
    let now = now_ms();
    let cooldowns = state
        .store
        .live_connection_cooldowns(now)
        .map_err(ApiError::storage)?;
    let resting = |target: &gateway_storage::ModelRoute| -> Option<u64> {
        cooldowns
            .get(&(target.source_id.clone(), target.model.clone()))
            .map(|(until, _)| *until)
    };
    let mut last_error = None;
    let mut ready = Vec::new();
    // Resting members are collected separately and sorted by recovery: the one
    // most likely to work comes first, rather than whichever the operator
    // happened to list first.
    let mut deferred: Vec<(u64, gateway_domain::ProviderConnection, String)> = Vec::new();
    for target in &chain {
        let Some(connection) = available_connection(state, &target.source_id, &target.model)?
        else {
            skips.push(SkipNote {
                source_id: target.source_id.clone(),
                account_id: String::new(),
                reason: "target_unavailable".to_owned(),
            });
            last_error = Some(ApiError::new(409, "ROUTE_TARGET_UNAVAILABLE"));
            continue;
        };
        match resting(target) {
            Some(until) => {
                // Resting, not failed: it is still a candidate, just not the
                // first one. Recorded once so "why was the primary skipped"
                // has an answer.
                skips.push(SkipNote {
                    source_id: target.source_id.clone(),
                    account_id: connection.credential_ref.clone().unwrap_or_default(),
                    reason: "account_resting".to_owned(),
                });
                deferred.push((until, connection, target.model.clone()));
            }
            None => ready.push((connection, target.model.clone())),
        }
    }
    deferred.sort_by_key(|(until, _, _)| *until);
    let mut order = ready;
    order.extend(
        deferred
            .into_iter()
            .map(|(_, connection, model)| (connection, model)),
    );
    if order.is_empty() {
        return Err(last_error.unwrap_or_else(|| ApiError::new(409, "ROUTE_TARGET_UNAVAILABLE")));
    }
    state
        .store
        .touch_model_route(&route.alias)
        .map_err(ApiError::storage)?;
    Ok(order)
}
