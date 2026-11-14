use anyhow::{anyhow, ensure, Result};
use rusqlite::{Connection, TransactionBehavior};

const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/001_initial.sql"),
    include_str!("../migrations/002_verification.sql"),
    include_str!("../migrations/003_source_plugin.sql"),
    include_str!("../migrations/004_plugin_execution.sql"),
    include_str!("../migrations/005_request_attribution.sql"),
];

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
    transaction
        .commit()
        .map_err(|_| anyhow!("database migration commit failed"))
}
