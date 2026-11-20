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
