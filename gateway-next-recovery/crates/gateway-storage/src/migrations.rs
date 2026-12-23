use anyhow::{anyhow, ensure, Result};
use rusqlite::{Connection, TransactionBehavior};

const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/001_initial.sql"),
    include_str!("../migrations/002_verification.sql"),
    include_str!("../migrations/003_source_plugin.sql"),
    include_str!("../migrations/004_plugin_execution.sql"),
    include_str!("../migrations/005_request_attribution.sql"),
    include_str!("../migrations/006_subscription.sql"),
    include_str!("../migrations/007_model_routes.sql"),
    include_str!("../migrations/008_subscription_revision.sql"),
    include_str!("../migrations/009_verification_lease.sql"),
    include_str!("../migrations/010_invalidate_pre_008_checks.sql"),
    include_str!("../migrations/011_source_account_pool.sql"),
    include_str!("../migrations/012_model_route_targets.sql"),
    include_str!("../migrations/013_source_adjustments.sql"),
    // Additive: no rewrite of existing rows, no default, no heuristic backfill.
    include_str!("../migrations/014_source_provider.sql"),
    // Groups are a new table pair plus two seeded empty rows. No existing route
    // is rewritten: an alias keeps meaning what it meant.
    include_str!("../migrations/015_route_groups.sql"),
    // Additive: records which collected members the operator removed, so the
    // next automatic collection does not put them back.
    include_str!("../migrations/016_route_group_exclusions.sql"),
    // Additive: one row per outbound attempt, joined to `requests` by request id.
    include_str!("../migrations/017_request_attempts.sql"),
    // Additive: timestamp of the last successful catalogue refresh; NULL means
    // the list is static or operator-entered.
    include_str!("../migrations/018_source_catalogue_status.sql"),
    // Additive: candidates skipped before an outbound attempt, separate from it.
    include_str!("../migrations/019_request_skips.sql"),
    // Additive: last valid community plugin registry for offline browsing.
    include_str!("../migrations/020_plugin_market_cache.sql"),
    // Additive: verified package versions as data. No row is active until an
    // explicit enable; the tarball is stored, never extracted or executed here.
    include_str!("../migrations/021_installed_packages.sql"),
    // Additive: richer per-source model metadata. `sources.models` stays the
    // compatibility list; this table keeps deprecated rows instead of dropping
    // a binding the moment an upstream catalogue stops listing it.
    include_str!("../migrations/022_source_models.sql"),
    // Additive: per-account catalogue rows used to build the source-level union.
    include_str!("../migrations/023_source_account_models.sql"),
    // Additive: new Provider connections (G1). Old `sources` rows are not
    // migrated or imported; a connection is created only by an explicit action.
    include_str!("../migrations/024_provider_connections.sql"),
    // Additive: a connection owns its catalogue and may hold one direct secret
    // encrypted with the connection id. Old source catalogues are not read.
    include_str!("../migrations/025_connection_models.sql"),
    // Additive: seed only the two empty system group names. Members are never
    // restored; the retired catalogue is not a data source.
    include_str!("../migrations/026_system_groups.sql"),
    // Additive: the vendor's credit multiplier per connection model (magpie rate).
    include_str!("../migrations/027_connection_model_rate.sql"),
    // Additive: operator-editable settings (the market mirror switch first).
    // Absent keys keep the environment/default behaviour.
    include_str!("../migrations/028_gateway_settings.sql"),
    // Additive: per-connection automatic check-in switch (default on).
    include_str!("../migrations/029_connection_checkin.sql"),
    // Additive: a group's ordering strategy and per-member weight, plus the
    // cached allowance reading and the per-(connection, model) cooldown. Every
    // group starts on `order` (the previous behaviour) at weight 1.
    include_str!("../migrations/030_route_strategy.sql"),
    // Additive: an hourly trend beside the current allowance reading. Nothing
    // routes on it; an empty table is the correct state for a deployment that
    // cannot read allowances at all.
    include_str!("../migrations/031_allowance_history.sql"),
    // Additive: the tagged catalogue on disk. It is ~8 MB and its host is slow
    // and jittery, so an in-memory-only cache meant every restart re-downloaded
    // it and every slow read surfaced as an error instead of the last good copy.
    include_str!("../migrations/032_tagged_cache.sql"),
    include_str!("../migrations/033_package_options.sql"),
    include_str!("../migrations/034_request_attribution.sql"),
    // Additive: prompt-cache counters as the upstream reported them, plus the
    // convention flag that keeps a hit rate from double-counting one family.
    include_str!("../migrations/035_request_cache_tokens.sql"),
    // Additive: what a request cost (written once, from the price known then),
    // the catalogue's own price per model, and the models.dev snapshot.
    include_str!("../migrations/036_cost_accounting.sql"),
    // Additive: the long-context rate set (past 200k tokens) beside the base one.
    include_str!("../migrations/037_price_over_200k.sql"),
    // Additive: the catalogue a plugin's `provider.models` starts from.
    include_str!("../migrations/038_catalog_models.sql"),
    // Additive: the request wire a package model speaks (`api.npm`). A missing
    // row keeps the OpenAI-compatible default every package had before this.
    include_str!("../migrations/039_package_model_wire.sql"),
    // Additive: a group member may be switched off without losing its place.
    include_str!("../migrations/040_group_member_enabled.sql"),
    // Additive: a group itself may be switched off, and takes a place in the list.
    include_str!("../migrations/041_group_enabled_order.sql"),
    // Additive: a group member may be a provider/model pattern.
    include_str!("../migrations/042_group_patterns.sql"),
    // Additive: a group may hold another group as a member.
    include_str!("../migrations/043_group_nested.sql"),
    // Additive: a manual pick, affinity, account/key binding and turn rules.
    include_str!("../migrations/044_group_manual_rules.sql"),
    // Additive: an explicit pin stops a package connection following version switches.
    include_str!("../migrations/045_package_pins.sql"),
    // Additive: reasoning tokens an upstream reports separately from output
    // (OpenAI `completion_tokens_details.reasoning_tokens`). NULL = not reported.
    include_str!("../migrations/046_request_reasoning_tokens.sql"),
    // Additive: a group member may be sent in its vendor's fast mode
    // (`fast` / `ultrafast`). Absent = standard, the previous behaviour.
    include_str!("../migrations/047_group_member_tiers.sql"),
];

/// The version a fully migrated database reports.
///
/// Exposed so tests assert against the migration list instead of a literal. Three
/// tests hardcoded `14`, and adding one migration turned a correct schema into
/// three failures — the assertion was testing its own duplicate of the number.
// `allow(dead_code)`: it is read only by tests, but hiding it behind `cfg(test)`
// would make the doc comment unreachable from the crate that maintains it. A
// non-test caller (a future `--schema-version` flag) is expected.
#[allow(dead_code)]
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub fn apply(connection: &mut Connection) -> Result<()> {
    // Read the version while holding the write reservation so concurrent opens
    // cannot race schema creation. SQL and the version advance commit together.
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| anyhow!("database migration transaction failed"))?;
    let version: i64 = transaction
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| anyhow!("database schema version unavailable"))?;
    ensure!(
        version >= 0 && version as usize <= MIGRATIONS.len(),
        "unsupported database schema version"
    );
    for (index, migration) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        transaction
            .execute_batch(migration)
            .map_err(|_| anyhow!("database migration failed"))?;
        transaction
            .pragma_update(None, "user_version", (index + 1) as i64)
            .map_err(|_| anyhow!("database schema version update failed"))?;
    }
    apply_attribution_repair(&transaction)?;
    transaction
        .commit()
        .map_err(|_| anyhow!("database migration commit failed"))
}

/// Repair databases created while the withdrawn key-limits build shipped a
/// different `005_key_limits.sql` under the same migration number.
///
/// Migrations are selected by `user_version` alone: such a database recorded
/// version 5 without ever adding `requests.key_id`, so version-based replay
/// silently skips the attribution step and later `key_id` queries would fail.
/// Rewriting migration 005 again is forbidden — executed history is immutable —
/// so the repair is introspection-based and idempotent instead: apply the
/// attribution SQL only when the column is genuinely missing. Obsolete
/// key-limits artifacts (per-key limit columns and usage tables) are left in
/// place untouched; the application no longer reads them.
fn apply_attribution_repair(connection: &Connection) -> Result<()> {
    let missing: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('requests') WHERE name = 'key_id'",
            [],
            |row| row.get(0),
        )
        .map(|count: i64| 1 - count.min(1))
        .map_err(|_| anyhow!("database schema inspection failed"))?;
    if missing == 0 {
        return Ok(());
    }
    connection
        .execute_batch(MIGRATIONS[4])
        .map_err(|_| anyhow!("database migration failed"))
}
