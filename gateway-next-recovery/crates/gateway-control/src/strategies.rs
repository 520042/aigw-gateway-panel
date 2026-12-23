//! Gateway-module routing strategies (`magpie.gateway`).
//!
//! A package's `<name>.gateway.js` exports `strategies = { <name>: (pool, seats,
//! options) => [indexes] }` (or an object with `order`). A group names one as
//! `<package short name>/<strategy>` — the same spelling magpie's routing picker
//! uses — and the gateway calls it to order candidates it already filtered.
//!
//! Differences from magpie, stated rather than hidden:
//!
//! * magpie runs the function in-process on moejs with a **20 ms** budget. This
//!   gateway runs it in an isolated child that stays **warm**: the module is
//!   imported once, and a decision is one line in and one line out. The warm call
//!   budget is defined in `gateway_rpc::CALL_BUDGET`, and third-party code still
//!   never runs in the gateway process. A package with no materialised directory
//!   (an install that was never enabled) falls back to one process per decision.
//! * A failure — throw, timeout, or an answer that is not a permutation — falls
//!   back to the listed order, exactly as magpie does, and the plan says why.
//! * `pace` and `tokens` are the same figures the built-in `pace` and `usage`
//!   strategies use (`Seat::pace` / `Seat::used_weight`); both are `null` when
//!   the reading or the traffic is missing, never a guessed 0.
use crate::{ApiError, GatewayContext};
use axum::{extract::State, Json};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

use crate::gateway_rpc::PackageHost;

/// Warm hosts, one per package directory, for the life of the process.
///
/// A process-wide registry rather than a `GatewayContext` field: the host is a
/// resource of the gateway process (like a connection pool), not of one request,
/// and threading it through every context constructor would add a field no
/// caller sets. Keyed by the materialised package directory, which is unique per
/// installed version.
/// Warm hosts by package directory, each with the package id whose options it
/// reads.
type WarmHosts = std::sync::Mutex<std::collections::HashMap<PathBuf, (Arc<PackageHost>, String)>>;

fn hosts() -> &'static WarmHosts {
    static HOSTS: std::sync::OnceLock<WarmHosts> = std::sync::OnceLock::new();
    HOSTS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub(crate) fn stop(state: &GatewayContext, package_id: &str) {
    let Some(root) = state.data_dir.as_deref() else {
        return;
    };
    let dir = crate::materialize::package_dir(root, package_id);
    let host = hosts()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&dir);
    if let Some((host, _)) = host {
        host.rpc.kill();
    }
}

/// The warm host for a package, started on first use and replaced when it dies.
fn host_for(package: &GatewayPackage) -> Option<Arc<PackageHost>> {
    let dir = package.dir.as_ref()?;
    if !dir.join("package.json").is_file() {
        return None;
    }
    let mut hosts = hosts()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((host, _)) = hosts.get(dir) {
        if host.rpc.alive() {
            return Some(host.clone());
        }
    }
    let host = Arc::new(crate::gateway_rpc::start(dir)?);
    // The package id travels with the host so `onUsage` reads that package's
    // options from the same store its strategies and hooks read.
    hosts.insert(dir.clone(), (host.clone(), package.package_id.clone()));
    Some(host)
}

/// One enabled package that ships a gateway module.
pub(crate) struct GatewayPackage {
    pub package_id: String,
    pub package: String,
    pub tarball: Vec<u8>,
    pub dir: Option<PathBuf>,
}

impl GatewayPackage {
    pub fn short(&self) -> String {
        crate::plugin_tools::short_name(&self.package)
    }
}

fn enabled_gateway_packages(state: &GatewayContext) -> Vec<GatewayPackage> {
    let Ok(all) = state.store.installed_packages() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for package in all {
        if !package.active {
            continue;
        }
        let manifest: Value = serde_json::from_str(&package.manifest).unwrap_or(Value::Null);
        if manifest.get("gateway").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let Ok(Some(tarball)) = state.store.installed_package_tarball(&package.id) else {
            continue;
        };
        let dir = state
            .data_dir
            .as_deref()
            .map(|root| crate::materialize::package_dir(root, &package.id));
        out.push(GatewayPackage {
            package_id: package.id.clone(),
            package: package.package.clone(),
            tarball,
            dir,
        });
    }
    out
}

/// The package a `<short>/<strategy>` prefix names: the short name first, the
/// full npm name second (the same two spellings tool names accept).
fn find(state: &GatewayContext, prefix: &str) -> Option<GatewayPackage> {
    let mut packages = enabled_gateway_packages(state);
    packages
        .iter()
        .position(|package| package.package == prefix)
        .or_else(|| {
            packages
                .iter()
                .position(|package| package.short() == prefix)
        })
        .map(|index| packages.remove(index))
}

/// Every strategy an enabled gateway package declares, for the console's picker.
pub(crate) fn discover(state: &GatewayContext) -> Vec<Value> {
    let mut out = Vec::new();
    for package in enabled_gateway_packages(state) {
        // The warm host already knows what it declares; a package that cannot be
        // hosted falls back to one discovery call, and a module that cannot be
        // read contributes nothing rather than a strategy that fails every time.
        let names = match host_for(&package) {
            Some(host) => host.strategies.clone(),
            None => match crate::provider_host::gateway_strategies(
                &package.tarball,
                package.dir.as_deref(),
            ) {
                Ok(names) => names,
                Err(_) => continue,
            },
        };
        for name in names {
            out.push(json!({
                "id": format!("{}/{}", package.short(), name),
                "name": name,
                "package": package.package,
                "package_id": package.package_id,
            }));
        }
    }
    out
}

/// A strategy's routing name: `<short>/<name>`.
pub(crate) fn is_plugin_strategy(strategy: &str) -> bool {
    strategy
        .split_once('/')
        .is_some_and(|(prefix, name)| !prefix.is_empty() && !name.is_empty())
}

/// Whether an enabled gateway package declares this strategy right now.
///
/// Used when a group is saved, so a typo is refused instead of silently becoming
/// the listed order on every request. A package disabled later still leaves the
/// group saved: the plan then says it fell back, which is the honest state.
pub(crate) fn declares(state: &GatewayContext, strategy: &str) -> bool {
    discover(state)
        .iter()
        .any(|entry| entry.get("id").and_then(Value::as_str) == Some(strategy))
}

/// Run one plugin strategy over the seats.
///
/// Returns the order, or why it could not be used. The caller falls back to the
/// listed order; this never invents one.
pub(crate) fn run(
    state: &GatewayContext,
    strategy: &str,
    pool: &str,
    seats: &[crate::routing::Seat],
    now: u64,
) -> Result<Vec<usize>, String> {
    // Time and attribute the decision in one place: every early return below is
    // a failure the Plugins page should see, and a wrapper cannot miss one.
    let started = std::time::Instant::now();
    let package = strategy
        .split_once('/')
        .and_then(|(prefix, _)| find(state, prefix))
        .map(|package| package.package_id);
    let result = run_inner(state, strategy, pool, seats, now);
    if let Some(package) = package {
        crate::plugin_stats::record(
            &crate::plugin_stats::scoped(state, &package),
            crate::plugin_stats::Call::Strategy,
            started.elapsed().as_millis() as u64,
            result.as_ref().err().map(String::as_str),
        );
    }
    result
}

fn run_inner(
    state: &GatewayContext,
    strategy: &str,
    pool: &str,
    seats: &[crate::routing::Seat],
    now: u64,
) -> Result<Vec<usize>, String> {
    let (prefix, name) = strategy
        .split_once('/')
        .ok_or_else(|| "not a plugin strategy".to_owned())?;
    let package =
        find(state, prefix).ok_or_else(|| format!("no enabled package named {prefix}"))?;
    let seats_json: Vec<Value> = seats.iter().map(|seat| seat_json(seat, now)).collect();
    // The pool's name, as the reference passes it.
    let pool_value = Value::String(pool.to_owned());
    // The operator's override, else the package's declared defaults: a strategy
    // such as `reserve/ceiling` reads its ceiling from here.
    let options = crate::packages::effective_options(state, &package.package_id);
    let order = match host_for(&package) {
        // The warm path: the module is imported once, and one request line gets
        // one answer. This is what makes a decision usable per request.
        Some(host) => {
            let answer = host.rpc.call(
                json!({
                    "op": "run",
                    "strategy": name,
                    "pool": pool_value,
                    "seats": seats_json,
                    "options": options,
                }),
                crate::gateway_rpc::CALL_BUDGET,
            )?;
            answer
                .get("order")
                .and_then(Value::as_array)
                .ok_or_else(|| "the strategy returned no order".to_owned())?
                .iter()
                .map(|value| {
                    value
                        .as_i64()
                        .ok_or_else(|| "the strategy returned a non-integer index".to_owned())
                })
                .collect::<Result<Vec<i64>, String>>()?
        }
        // No materialised directory (a test, or an install that was never
        // enabled): one process for this decision.
        None => crate::provider_host::gateway_order(
            &package.tarball,
            package.dir.as_deref(),
            name,
            &pool_value,
            &seats_json,
            &options,
        )?,
    };
    // A strategy may only reorder what the gateway filtered: every index exactly
    // once, nothing added, nothing dropped. Anything else is a failure, not an
    // order to trust.
    if order.len() != seats.len() {
        return Err("the strategy did not order every seat".to_owned());
    }
    let mut seen = vec![false; seats.len()];
    let mut out = Vec::with_capacity(order.len());
    for index in order {
        let index = usize::try_from(index)
            .ok()
            .filter(|index| *index < seats.len())
            .ok_or_else(|| "the strategy returned an index out of range".to_owned())?;
        if seen[index] {
            return Err("the strategy repeated a seat".to_owned());
        }
        seen[index] = true;
        out.push(index);
    }
    Ok(out)
}

fn seat_json(seat: &crate::routing::Seat, now: u64) -> Value {
    json!({
        "key": seat.connection_id,
        // A subscription's id, or null for a key lane — the package
        // `middleware-reserve` uses exactly this to prefer subscriptions.
        "account": seat.account,
        "known": seat.allowance.as_ref().is_some_and(|allowance| allowance.is_known()),
        "learns": seat.allowance.as_ref().is_some_and(|allowance| allowance.provenance == "package"),
        // Percent used (0..100), which is also the unit the reference documents;
        // NOT the last-used time.
        "used": seat.used_percent,
        "soon": seat.allowance.as_ref().and_then(|allowance| allowance.expires_at),
        "weight": seat.weight,
        "resting": seat.cooling_until.is_some_and(|until| until > now),
        // The built-in `pace` figure: share left per hour until the soonest
        // deadline of this member's allowance reading. `null` when there is no
        // reading or no usable deadline (never a guessed 0).
        "pace": seat.pace,
        // Decayed tokens this gateway sent through the member lately — the
        // built-in `usage` weight. `null` when the member has served nothing
        // in the window; the reference spells a key with no reading "fewest
        // tokens lately".
        "tokens": seat.used_weight,
    })
}

/// Hand one finished request's row to every warm gateway module that declares
/// `onUsage`. Fire-and-forget by design: a row the plugin is too busy for is
/// dropped, and a throwing hook cannot affect a request that already finished.
///
/// The row carries no prompt, body or error text — exactly the fields the
/// reference lists.
pub(crate) fn report_usage(state: &GatewayContext, record: &gateway_domain::RequestRecord) {
    let Some(root) = state.data_dir.as_deref() else {
        return;
    };
    let hosts: Vec<(Arc<PackageHost>, String)> = hosts()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|(dir, (host, package_id))| {
            **dir == crate::materialize::package_dir(root, package_id)
                && host.usage
                && host.rpc.alive()
        })
        .map(|(_, entry)| entry.clone())
        .collect();
    if hosts.is_empty() {
        return;
    }
    let provider = state
        .store
        .provider_connection(&record.source_id)
        .ok()
        .flatten()
        .map(|connection| {
            (
                connection.provider_id.clone(),
                connection.credential_ref.clone(),
            )
        });
    let row = json!({
        "request_id": record.id,
        "provider": provider.as_ref().map(|(provider, _)| provider.clone()),
        "source": record.source_id,
        "account": provider.and_then(|(_, account)| account),
        "key": record.key_id,
        "model": record.model,
        "input_tokens": record.usage.input_tokens,
        "output_tokens": record.usage.output_tokens,
        "total_tokens": record.usage.total_tokens,
        "cache_read_tokens": record.usage.cache_read_tokens,
        "cache_write_tokens": record.usage.cache_write_tokens,
        // Money as recorded; null when no price was known.
        "cost": record.cost_usd,
        "ms": record.duration_ms,
        "ttft_ms": record.ttfb_ms,
        "status": record.status,
        "error": record.error_code,
    });
    for (host, package_id) in hosts {
        // The same options the package's strategies and middleware read: one
        // store per plugin, not a second copy made for the usage row.
        let options = crate::packages::effective_options(state, &package_id);
        let _ = host
            .rpc
            .notify(json!({ "op": "usage", "row": row, "options": options }));
    }
}

/// `GET /api/v1/strategies`: what a group's strategy may name.
pub async fn list(State(state): State<GatewayContext>) -> Result<Json<Value>, ApiError> {
    let builtin: Vec<&str> = [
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
    ]
    .to_vec();
    let discover_state = state.clone();
    let plugins = tokio::task::spawn_blocking(move || discover(&discover_state))
        .await
        .unwrap_or_default();
    Ok(Json(json!({
        "builtin": builtin,
        "plugins": plugins,
    })))
}
