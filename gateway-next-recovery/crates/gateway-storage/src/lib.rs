pub mod allowances;
pub mod groups;
mod keys;
pub mod market;
mod migrations;
pub mod models;
pub mod packages;
mod plugin_execution;
pub mod prices;
pub mod provider_connections;
pub mod requests;
pub mod retirement;
mod routes;
pub mod settings;
mod sources;
mod subscription;
mod verification;

pub use routes::ModelRoute;

use anyhow::{anyhow, ensure, Result};
use rusqlite::Connection;
use std::{
    fs,
    path::Path,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

/// Single-node SQLite storage. The mutex serializes this connection while WAL
/// permits other connections to read committed data concurrently.
pub struct Store {
    connection: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(!path.as_os_str().is_empty(), "database path is required");
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|_| anyhow!("database directory unavailable"))?;
        }
        let mut connection = Connection::open(path).map_err(|_| anyhow!("database open failed"))?;
        connection
            .busy_timeout(Duration::from_secs(5))
            .map_err(|_| anyhow!("database configuration failed"))?;
        let journal: String = connection
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(|_| anyhow!("database WAL configuration failed"))?;
        ensure!(
            journal.eq_ignore_ascii_case("wal"),
            "database WAL mode required"
        );
        connection
            .execute_batch(
                "PRAGMA foreign_keys = ON;
                 PRAGMA synchronous = FULL;
                 PRAGMA secure_delete = ON;
                 PRAGMA trusted_schema = OFF;",
            )
            .map_err(|_| anyhow!("database configuration failed"))?;
        migrations::apply(&mut connection)?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    fn connection(&self) -> Result<MutexGuard<'_, Connection>> {
        self.connection
            .lock()
            .map_err(|_| anyhow!("database connection unavailable"))
    }
}

#[cfg(test)]
mod plugin_execution_tests;
#[cfg(test)]
mod tests;
