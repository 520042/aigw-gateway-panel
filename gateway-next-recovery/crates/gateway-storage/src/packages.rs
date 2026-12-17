//! Verified community package versions.
//!
//! A row is evidence that one exact tarball was fetched, its sha512 matched the
//! registry metadata, and its contents were enumerated under caps. The bytes are
//! kept so a future runtime can materialise exactly what was verified. Nothing in
//! this module extracts, executes, or routes to a package.
use crate::Store;
use anyhow::{anyhow, Result};
use rusqlite::{params, OptionalExtension, TransactionBehavior};

pub enum PackageSwitch {
    Applied { migrated: usize },
    TargetMissing,
    ActiveChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackage {
    pub id: String,
    pub package: String,
    pub version: String,
    pub integrity: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub installed_at: u64,
    pub active: bool,
    pub disabled_at: Option<u64>,
    /// Allowlisted package.json summary as JSON, not the raw manifest.
    pub manifest: String,
    /// JSON array of file paths inside the tarball, for audit.
    pub files: String,
}

impl Store {
    /// Insert one verified version. The uniqueness rule is `(package, version)`,
    /// so re-installing the same artefact is a conflict rather than a second row.
    pub fn insert_installed_package(
        &self,
        package: &InstalledPackage,
        tarball: &[u8],
    ) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO installed_packages
                     (id, package, version, integrity, sha256, size_bytes, installed_at,
                      active, disabled_at, manifest, files, tarball)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    package.id,
                    package.package,
                    package.version,
                    package.integrity,
                    package.sha256,
                    package.size_bytes as i64,
                    package.installed_at as i64,
                    package.active as i64,
                    package.disabled_at.map(|value| value as i64),
                    package.manifest,
                    package.files,
                    tarball,
                ],
            )
            .map_err(|_| anyhow!("installed package insert failed"))?;
        Ok(())
    }

    pub fn installed_packages(&self) -> Result<Vec<InstalledPackage>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT id, package, version, integrity, sha256, size_bytes, installed_at,
                        active, disabled_at, manifest, files
                 FROM installed_packages
                 ORDER BY package, installed_at DESC, version DESC",
            )
            .map_err(|_| anyhow!("installed package query failed"))?;
        let rows = statement
            .query_map([], row_to_package)
            .map_err(|_| anyhow!("installed package query failed"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| anyhow!("installed package query failed"))
    }

    pub fn installed_package(&self, id: &str) -> Result<Option<InstalledPackage>> {
        self.connection()?
            .query_row(
                "SELECT id, package, version, integrity, sha256, size_bytes, installed_at,
                        active, disabled_at, manifest, files
                 FROM installed_packages WHERE id = ?1",
                [id],
                row_to_package,
            )
            .optional()
            .map_err(|_| anyhow!("installed package query failed"))
    }

    pub fn installed_package_by_version(
        &self,
        package: &str,
        version: &str,
    ) -> Result<Option<InstalledPackage>> {
        self.connection()?
            .query_row(
                "SELECT id, package, version, integrity, sha256, size_bytes, installed_at,
                        active, disabled_at, manifest, files
                 FROM installed_packages WHERE package = ?1 AND version = ?2",
                params![package, version],
                row_to_package,
            )
            .optional()
            .map_err(|_| anyhow!("installed package query failed"))
    }

    /// Operator overrides for one package's `magpie.options`.
    ///
    /// `None` means "use the package's declared defaults"; an empty object is an
    /// explicit override that clears them, and the two are different states.
    pub fn package_options(&self, package_id: &str) -> Result<Option<serde_json::Value>> {
        let stored: Option<String> = self
            .connection()?
            .query_row(
                "SELECT options FROM package_options WHERE package_id = ?1",
                [package_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| anyhow!("package options query failed"))?;
        Ok(stored.and_then(|text| serde_json::from_str(&text).ok()))
    }

    pub fn save_package_options(
        &self,
        package_id: &str,
        options: &serde_json::Value,
        now: u64,
    ) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO package_options (package_id, options, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(package_id) DO UPDATE SET options = excluded.options,
                     updated_at = excluded.updated_at",
                params![package_id, options.to_string(), now as i64],
            )
            .map_err(|_| anyhow!("package options save failed"))?;
        Ok(())
    }

    pub fn clear_package_options(&self, package_id: &str) -> Result<()> {
        self.connection()?
            .execute(
                "DELETE FROM package_options WHERE package_id = ?1",
                [package_id],
            )
            .map_err(|_| anyhow!("package options clear failed"))?;
        Ok(())
    }

    /// The verified tarball, for a future controlled runtime. Not exposed as JSON.
    pub fn installed_package_tarball(&self, id: &str) -> Result<Option<Vec<u8>>> {
        self.connection()?
            .query_row(
                "SELECT tarball FROM installed_packages WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| anyhow!("installed package tarball query failed"))
    }

    /// Make `id` the only active version of its package.
    ///
    /// Runs as one transaction: either the old active row is cleared and the new
    /// one set, or neither changes. It never chooses a different version on its
    /// own — the caller names the row.
    pub fn activate_installed_package(&self, id: &str) -> Result<bool> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| anyhow!("installed package activation failed"))?;
        let package: Option<String> = transaction
            .query_row(
                "SELECT package FROM installed_packages WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| anyhow!("installed package activation failed"))?;
        let Some(package) = package else {
            return Ok(false);
        };
        transaction
            .execute(
                "UPDATE installed_packages SET active = 0 WHERE package = ?1 AND active = 1",
                [&package],
            )
            .map_err(|_| anyhow!("installed package activation failed"))?;
        transaction
            .execute(
                "UPDATE installed_packages SET active = 1, disabled_at = NULL WHERE id = ?1",
                [id],
            )
            .map_err(|_| anyhow!("installed package activation failed"))?;
        transaction
            .commit()
            .map_err(|_| anyhow!("installed package activation failed"))?;
        Ok(true)
    }

    /// Commit the active slot and its existing version followers together.
    /// Rollback names the expected current slot so a stale request cannot undo
    /// a concurrent switch. The target must still be the artefact inspected.
    pub fn switch_package_with_followers(
        &self,
        target: &InstalledPackage,
        expected_active: Option<&str>,
        fingerprint: &str,
        now: u64,
    ) -> Result<PackageSwitch> {
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM installed_packages
              WHERE id = ?1 AND package = ?2 AND version = ?3 AND sha256 = ?4)",
            params![target.id, target.package, target.version, target.sha256],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            return Ok(PackageSwitch::TargetMissing);
        }
        let previous: Option<(String, String, String)> = tx.query_row(
            "SELECT id, version, sha256 FROM installed_packages WHERE package = ?1 AND active = 1",
            [&target.package],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?;
        if previous.as_ref().is_some_and(|(id, _, _)| id == &target.id) {
            return Ok(PackageSwitch::Applied { migrated: 0 });
        }
        if expected_active
            .is_some_and(|expected| previous.as_ref().map(|p| p.0.as_str()) != Some(expected))
        {
            return Ok(PackageSwitch::ActiveChanged);
        }
        tx.execute(
            "UPDATE installed_packages SET active = 0 WHERE package = ?1 AND active = 1",
            [&target.package],
        )?;
        tx.execute(
            "UPDATE installed_packages SET active = 1, disabled_at = NULL WHERE id = ?1",
            [&target.id],
        )?;
        let migrated = match previous {
            Some((_, version, sha256)) => {
                let moved: Vec<String> = {
                    let mut statement = tx.prepare(
                        "SELECT id FROM provider_connections
                         WHERE implementation_kind = 'package' AND package_name = ?1
                             AND package_version = ?2 AND package_sha256 = ?3
                             AND id NOT IN (SELECT connection_id FROM provider_connection_package_pins)",
                    )?;
                    let rows = statement
                        .query_map(params![target.package, version, sha256], |row| {
                            row.get::<_, String>(0)
                        })?;
                    rows.collect::<rusqlite::Result<Vec<String>>>()?
                };
                for id in &moved {
                    tx.execute(
                        "UPDATE provider_connections SET package_version = ?2,
                             package_sha256 = ?3, execution_fingerprint = ?4,
                             revision = revision + 1, updated_at = ?5
                         WHERE id = ?1",
                        params![id, target.version, target.sha256, fingerprint, now],
                    )?;
                    // The catalogue and its wire map were produced by the previous
                    // package's code. Carrying them over would publish targets
                    // nobody synced against the new version, so they are withdrawn
                    // together with the switch; the operator re-syncs.
                    tx.execute(
                        "DELETE FROM provider_connection_models WHERE connection_id = ?1",
                        [id],
                    )?;
                    tx.execute(
                        "DELETE FROM package_model_wires WHERE connection_id = ?1",
                        [id],
                    )?;
                }
                moved.len()
            }
            None => 0,
        };
        tx.commit()?;
        Ok(PackageSwitch::Applied { migrated })
    }

    /// Deactivate `id` without selecting a replacement.
    pub fn disable_installed_package(&self, id: &str, now: u64) -> Result<bool> {
        let changed = self
            .connection()?
            .execute(
                "UPDATE installed_packages
                 SET active = 0, disabled_at = ?2
                 WHERE id = ?1",
                params![id, now as i64],
            )
            .map_err(|_| anyhow!("installed package disable failed"))?;
        Ok(changed > 0)
    }

    /// Remove one installed version entirely (row + stored tarball). The
    /// operator asked for it explicitly; nothing else is touched.
    pub fn delete_installed_package(&self, id: &str) -> Result<bool> {
        let changed = self
            .connection()?
            .execute("DELETE FROM installed_packages WHERE id = ?1", [id])
            .map_err(|_| anyhow!("installed package delete failed"))?;
        Ok(changed > 0)
    }
}

fn row_to_package(row: &rusqlite::Row<'_>) -> rusqlite::Result<InstalledPackage> {
    Ok(InstalledPackage {
        id: row.get(0)?,
        package: row.get(1)?,
        version: row.get(2)?,
        integrity: row.get(3)?,
        sha256: row.get(4)?,
        size_bytes: row.get::<_, i64>(5)? as u64,
        installed_at: row.get::<_, i64>(6)? as u64,
        active: row.get::<_, i64>(7)? != 0,
        disabled_at: row.get::<_, Option<i64>>(8)?.map(|value| value as u64),
        manifest: row.get(9)?,
        files: row.get(10)?,
    })
}
