//! Read-only counts for the G6 retirement preview.
//!
//! The legacy source tables are kept after G6 as backup/audit data. Nothing here
//! reads a credential or changes a row: the console needs to state how much old
//! data is being retained, and the acceptance script needs the same numbers
//! before and after the switch to prove that retirement did not delete anything.

use crate::Store;
use anyhow::{anyhow, Result};
use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
pub struct LegacyCounts {
    pub sources: u64,
    pub enabled_sources: u64,
    pub source_models: u64,
    pub source_accounts: u64,
    pub source_account_models: u64,
    pub source_adjustments: u64,
    pub verification_batches: u64,
    pub aliases: u64,
    pub alias_legacy_targets: u64,
    pub group_legacy_members: u64,
    pub free_legacy_members: u64,
    pub requests: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ConnectionCounts {
    pub total: u64,
    pub enabled: u64,
    pub with_credential: u64,
    pub models: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AccountCounts {
    pub total: u64,
    pub bound_to_connections: u64,
    pub bound_to_legacy_sources: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct RetirementPreview {
    /// True when any legacy row still exists. The console shows the panel only then.
    pub legacy_present: bool,
    pub legacy: LegacyCounts,
    pub connections: ConnectionCounts,
    pub accounts: AccountCounts,
}

impl Store {
    /// Count every legacy table the switch keeps. One connection lock for the
    /// whole snapshot so the counts describe one database state.
    pub fn retirement_preview(&self) -> Result<RetirementPreview> {
        let connection = self.connection()?;
        let count = |sql: &str| -> Result<u64> {
            connection
                .query_row(sql, [], |row| row.get::<_, i64>(0))
                .map(|value| value.max(0) as u64)
                .map_err(|_| anyhow!("retirement count failed"))
        };
        let legacy = LegacyCounts {
            sources: count("SELECT COUNT(*) FROM sources")?,
            enabled_sources: count("SELECT COUNT(*) FROM sources WHERE enabled = 1")?,
            source_models: count("SELECT COUNT(*) FROM source_models")?,
            source_accounts: count("SELECT COUNT(*) FROM source_account")?,
            source_account_models: count("SELECT COUNT(*) FROM source_account_models")?,
            source_adjustments: count("SELECT COUNT(*) FROM source_adjustments")?,
            verification_batches: count("SELECT COUNT(*) FROM verification_batches")?,
            aliases: count("SELECT COUNT(*) FROM model_routes")?,
            alias_legacy_targets: count(
                "SELECT (SELECT COUNT(*) FROM model_routes WHERE source_id NOT LIKE 'pc\\_%' ESCAPE '\\')
                      + (SELECT COUNT(*) FROM model_route_targets WHERE source_id NOT LIKE 'pc\\_%' ESCAPE '\\')",
            )?,
            group_legacy_members: count(
                "SELECT COUNT(*) FROM route_group_members WHERE source_id NOT LIKE 'pc\\_%' ESCAPE '\\'",
            )?,
            free_legacy_members: count(
                "SELECT COUNT(*) FROM route_group_members
                 WHERE group_name = 'free' AND source_id NOT LIKE 'pc\\_%' ESCAPE '\\'",
            )?,
            requests: count("SELECT COUNT(*) FROM requests")?,
        };
        let connections = ConnectionCounts {
            total: count("SELECT COUNT(*) FROM provider_connections")?,
            enabled: count("SELECT COUNT(*) FROM provider_connections WHERE enabled = 1")?,
            with_credential: count(
                "SELECT COUNT(*) FROM provider_connections
                 WHERE auth_kind = 'none' OR credential_ref IS NOT NULL
                    OR encrypted_secret IS NOT NULL",
            )?,
            models: count("SELECT COUNT(*) FROM provider_connection_models")?,
        };
        let accounts = AccountCounts {
            total: count("SELECT COUNT(*) FROM subscription_accounts")?,
            bound_to_connections: count(
                "SELECT COUNT(DISTINCT credential_ref) FROM provider_connections
                 WHERE credential_ref IS NOT NULL",
            )?,
            bound_to_legacy_sources: count(
                "SELECT COUNT(DISTINCT account_id) FROM source_account",
            )?,
        };
        let legacy_present = legacy.sources > 0
            || legacy.source_models > 0
            || legacy.source_accounts > 0
            || legacy.alias_legacy_targets > 0
            || legacy.group_legacy_members > 0
            || legacy.source_adjustments > 0
            || legacy.verification_batches > 0;
        Ok(RetirementPreview {
            legacy_present,
            legacy,
            connections,
            accounts,
        })
    }
}
