use super::*;
use gateway_credentials::Vault;
use gateway_domain::{AuthKind, RequestRecord, Source, Usage};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::Arc};
use tempfile::tempdir;

fn source_fixture(id: &str) -> Source {
    Source {
        id: id.to_owned(),
        name: "test source".into(),
        base_url: "https://example.invalid/v1".into(),
        auth_kind: AuthKind::Bearer,
        plugin_id: "openai-compatible".into(),
        provider_id: None,
        enabled: true,
        allow_private: false,
        is_demo: true,
        models: vec!["test-model".into(), "model-with-引号-\"".into()],
        has_secret: false,
        status: "configured".into(),
        last_error: None,
        updated_at: 123,
    }
}

fn connection_fixture(id: &str, account: Option<&str>) -> gateway_domain::ProviderConnection {
    gateway_domain::ProviderConnection {
        id: id.into(),
        provider_id: "demo".into(),
        display_name: id.into(),
        site: None,
        implementation_kind: "first_party".into(),
        implementation_id: Some("openai-compatible".into()),
        package_name: None,
        package_version: None,
        package_sha256: None,
        execution_fingerprint: None,
        base_url: Some("https://example.invalid/v1".into()),
        allow_private: false,
        auth_kind: "oauth".into(),
        credential_ref: account.map(str::to_owned),
        capabilities: vec!["chat".into(), "models".into()],
        enabled: true,
        status: "ready".into(),
        last_error: None,
        revision: 1,
        created_at: 1,
        updated_at: 1,
        checkin_enabled: true,
    }
}

#[test]
fn package_switch_rolls_back_slot_and_followers_together() -> anyhow::Result<()> {
    use crate::packages::{InstalledPackage, PackageSwitch};
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("switch.db"))?;
    let version = |id: &str, version: &str, sha: &str, active: bool| InstalledPackage {
        id: id.into(),
        package: "fixture-package".into(),
        version: version.into(),
        integrity: String::new(),
        sha256: sha.repeat(64),
        size_bytes: 0,
        installed_at: 1,
        active,
        disabled_at: None,
        manifest: "{}".into(),
        files: "[]".into(),
    };
    let old = version("pkg_old", "1.0.0", "a", true);
    let new = version("pkg_new", "2.0.0", "b", false);
    let pin = version("pkg_pin", "0.9.0", "c", false);
    for package in [&old, &new, &pin] {
        store.insert_installed_package(package, &[])?;
    }
    for (id, package) in [("pc_follow", &old), ("pc_pin", &pin)] {
        let mut row = connection_fixture(id, None);
        row.implementation_kind = "package".into();
        row.implementation_id = None;
        row.package_name = Some(package.package.clone());
        row.package_version = Some(package.version.clone());
        row.package_sha256 = Some(package.sha256.clone());
        row.execution_fingerprint = Some("previous".into());
        store.create_provider_connection(&row, None)?;
        store.replace_package_model_wires(id, &[("m".into(), "anthropic".into())])?;
        store.replace_provider_connection_models(
            id,
            &[gateway_domain::ProviderConnectionModel {
                model: "m".into(),
                display_name: None,
                owned_by: None,
                context_window: None,
                max_output_tokens: None,
                modalities: vec!["text".into()],
                reasoning: false,
                free: false,
                rate: 0.0,
                cost: None,
                status: "available".into(),
                fetched_at: Some(1),
                first_seen_at: 1,
                last_seen_at: 1,
            }],
        )?;
    }
    store.connection()?.execute_batch("CREATE TRIGGER fixture_abort_move BEFORE UPDATE OF package_version ON provider_connections BEGIN SELECT RAISE(ABORT, 'fixture'); END;")?;
    assert!(store
        .switch_package_with_followers(&new, None, "updated", 2)
        .is_err());
    assert!(store.installed_package(&old.id)?.unwrap().active);
    assert!(!store.installed_package(&new.id)?.unwrap().active);
    assert_eq!(store.provider_connection("pc_follow")?.unwrap().revision, 1);
    store
        .connection()?
        .execute_batch("DROP TRIGGER fixture_abort_move;")?;
    assert!(matches!(
        store.switch_package_with_followers(&new, Some(&pin.id), "updated", 2)?,
        PackageSwitch::ActiveChanged
    ));
    assert!(matches!(
        store.switch_package_with_followers(&new, Some(&old.id), "updated", 2)?,
        PackageSwitch::Applied { migrated: 1 }
    ));
    assert!(matches!(
        store.switch_package_with_followers(&new, Some(&old.id), "updated", 3)?,
        PackageSwitch::Applied { migrated: 0 }
    ));
    let moved = store.provider_connection("pc_follow")?.unwrap();
    assert_eq!(moved.package_version.as_deref(), Some(new.version.as_str()));
    assert_eq!(moved.package_sha256.as_deref(), Some(new.sha256.as_str()));
    assert_eq!(moved.execution_fingerprint.as_deref(), Some("updated"));
    assert_eq!(moved.revision, 2);
    // The catalogue and wire map came from the previous version's code; they
    // must not be published as if they had been synced against the new one.
    assert!(store.provider_connection_models("pc_follow")?.is_empty());
    assert_eq!(store.package_model_wire("pc_follow", "m")?, None);
    let pinned = store.provider_connection("pc_pin")?.unwrap();
    assert_eq!(
        pinned.package_version.as_deref(),
        Some(pin.version.as_str())
    );
    assert_eq!(pinned.revision, 1);
    // A connection pinned to another version is untouched, catalogue included.
    assert_eq!(store.provider_connection_models("pc_pin")?.len(), 1);
    assert_eq!(
        store.package_model_wire("pc_pin", "m")?.as_deref(),
        Some("anthropic")
    );
    Ok(())
}

#[test]
fn catalogue_and_wire_commit_together_and_reject_an_old_connection_revision() -> anyhow::Result<()>
{
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("catalogue.db"))?;
    let mut snapshot = connection_fixture("pc_catalogue", None);
    snapshot.base_url = None;
    store.create_provider_connection(&snapshot, None)?;
    let row = |model: &str| gateway_domain::ProviderConnectionModel {
        model: model.into(),
        display_name: None,
        owned_by: None,
        context_window: None,
        max_output_tokens: None,
        modalities: vec!["text".into()],
        reasoning: false,
        free: false,
        rate: 0.0,
        cost: None,
        status: "available".into(),
        fetched_at: Some(2),
        first_seen_at: 2,
        last_seen_at: 2,
    };
    assert!(store.commit_provider_catalogue(
        &snapshot,
        &[row("old")],
        &[("old".into(), "anthropic".into())],
        None,
        2
    )?);
    store.connection()?.execute_batch("CREATE TRIGGER fixture_abort_wire BEFORE INSERT ON package_model_wires BEGIN SELECT RAISE(ABORT, 'fixture'); END;")?;
    assert!(store
        .commit_provider_catalogue(
            &snapshot,
            &[row("new")],
            &[("new".into(), "anthropic".into())],
            Some("https://fixture.invalid/v1"),
            3
        )
        .is_err());
    assert_eq!(
        store.provider_connection_models(&snapshot.id)?[0].model,
        "old"
    );
    assert_eq!(
        store.package_model_wire(&snapshot.id, "old")?.as_deref(),
        Some("anthropic")
    );
    let unchanged = store.provider_connection(&snapshot.id)?.unwrap();
    assert!(unchanged.base_url.is_none());
    assert_eq!(unchanged.updated_at, 2);
    store
        .connection()?
        .execute_batch("DROP TRIGGER fixture_abort_wire;")?;
    assert!(store.set_provider_connection_auth_kind(&snapshot.id, "none", 4)?);
    assert!(!store.commit_provider_catalogue(
        &snapshot,
        &[row("late")],
        &[],
        Some("https://fixture.invalid/v1"),
        5
    )?);
    store.record_catalogue_error(&snapshot.id, snapshot.revision, "STALE_FIXTURE", 5)?;
    assert_eq!(
        store.provider_connection_models(&snapshot.id)?[0].model,
        "old"
    );
    let current = store.provider_connection(&snapshot.id)?.unwrap();
    assert!(current.last_error.is_none());
    assert!(store.commit_provider_catalogue(
        &current,
        &[row("new")],
        &[],
        Some("https://fixture.invalid/v1"),
        6
    )?);
    assert_eq!(
        store.provider_connection_models(&snapshot.id)?[0].model,
        "new"
    );
    assert_eq!(store.package_model_wire(&snapshot.id, "old")?, None);
    let updated = store.provider_connection(&snapshot.id)?.unwrap();
    assert_eq!(updated.revision, current.revision + 1);
    assert_eq!(
        updated.base_url.as_deref(),
        Some("https://fixture.invalid/v1")
    );
    Ok(())
}

fn request_fixture(id: &str, created_at: u64) -> RequestRecord {
    RequestRecord {
        id: id.into(),
        source_id: "source-a".into(),
        model: "test-model".into(),
        key_id: None,
        status: "completed".into(),
        status_code: 200,
        error_code: None,
        stream: true,
        ttfb_ms: Some(8),
        duration_ms: 20,
        usage: Usage {
            input_tokens: Some(5),
            output_tokens: Some(7),
            total_tokens: Some(12),
            cache_read_tokens: None,
            cache_write_tokens: None,
            prompt_includes_cache: false,
            reasoning_tokens: None,
        },
        purpose: None,
        agent: None,
        cost_usd: None,
        created_at,
    }
}

#[test]
fn opens_wal_versioned_database_and_restarts_without_reinitializing() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("data").join("gateway.db");
    let store = Store::open(&path)?;
    let inspection = Connection::open(&path)?;
    assert_eq!(
        inspection.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))?,
        "wal"
    );
    assert_eq!(
        inspection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?,
        crate::migrations::SCHEMA_VERSION
    );
    assert_eq!(
        store
            .connection()?
            .query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))?,
        1
    );
    assert!(store.sources()?.is_empty());
    assert!(store.keys()?.is_empty());
    assert!(store.requests()?.is_empty());
    store.save_source(source_fixture("source-a"), None)?;
    drop(store);
    let reopened = Store::open(&path)?;
    assert_eq!(reopened.sources()?.len(), 1);
    assert_eq!(
        inspection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?,
        crate::migrations::SCHEMA_VERSION
    );
    assert!(Store::open(Path::new("")).is_err());
    assert!(Store::open(dir.path()).is_err());
    Ok(())
}

#[test]
fn rejects_future_schema_and_rolls_back_failed_migration() -> Result<()> {
    let dir = tempdir()?;
    let future = dir.path().join("future.db");
    let connection = Connection::open(&future)?;
    connection.execute_batch("PRAGMA user_version = 999; CREATE TABLE sentinel (value TEXT);")?;
    drop(connection);
    assert!(Store::open(&future).is_err());
    let connection = Connection::open(&future)?;
    assert_eq!(
        connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?,
        999
    );
    assert!(connection
        .query_row(
            "SELECT name FROM sqlite_master WHERE name = 'sources'",
            [],
            |row| row.get::<_, String>(0)
        )
        .optional()?
        .is_none());

    let failed = dir.path().join("failed.db");
    let connection = Connection::open(&failed)?;
    connection.execute_batch("CREATE TABLE access_keys (sentinel TEXT);")?;
    drop(connection);
    assert!(Store::open(&failed).is_err());
    let connection = Connection::open(&failed)?;
    assert_eq!(
        connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?,
        0
    );
    assert!(connection
        .query_row(
            "SELECT name FROM sqlite_master WHERE name = 'sources'",
            [],
            |row| row.get::<_, String>(0)
        )
        .optional()?
        .is_none());
    Ok(())
}

#[test]
fn source_crud_restart_and_explicit_secret_semantics() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let vault = Vault::open(&dir.path().join("vault.key"))?;
    let store = Store::open(&path)?;
    assert!(store.source("missing")?.is_none());
    assert!(!store.delete_source("missing")?);
    assert!(store.set_source_status("missing", "ready", None).is_err());
    let encrypted = vault.encrypt("fake-source-secret", "source-a")?;
    let saved = store.save_source(source_fixture("source-a"), Some(encrypted.clone()))?;
    assert!(saved.has_secret);
    assert_eq!(store.sources()?.len(), 1);
    let loaded = store.source("source-a")?.unwrap();
    assert_eq!(
        serde_json::to_value(&loaded.source)?,
        serde_json::to_value(&saved)?
    );
    assert_eq!(loaded.encrypted_secret.as_deref(), Some(encrypted.as_str()));
    let mut edited = loaded.source;
    edited.name = "edited ' name".into();
    edited.enabled = false;
    edited.allow_private = true;
    edited.models = vec!["updated-model".into()];
    edited.updated_at = 456;
    // Deliberately stale DTO flag: the encrypted-secret argument is authoritative.
    edited.has_secret = false;
    let saved = store.save_source(edited, Some(encrypted.clone()))?;
    assert!(saved.has_secret);
    assert_eq!(store.sources()?.len(), 1);
    store.set_source_status("source-a", "verified", Some("test_error_code"))?;
    let loaded = store.source("source-a")?.unwrap();
    assert!(loaded.source.is_demo);
    assert_eq!(loaded.source.status, "verified");
    assert_eq!(loaded.source.last_error.as_deref(), Some("test_error_code"));
    assert!(loaded.source.updated_at >= saved.updated_at);
    assert_eq!(loaded.source.enabled, saved.enabled);
    assert_eq!(loaded.source.models, saved.models);
    assert_eq!(loaded.encrypted_secret, Some(encrypted.clone()));
    store.set_source_status("source-a", "ready", None)?;
    drop(store);

    let store = Store::open(&path)?;
    let loaded = store.source("source-a")?.unwrap();
    assert!(loaded.source.last_error.is_none());
    assert_eq!(loaded.encrypted_secret.as_deref(), Some(encrypted.as_str()));
    assert_eq!(
        vault.decrypt(loaded.encrypted_secret.as_deref().unwrap(), "source-a")?,
        "fake-source-secret"
    );
    // Regression: adding a column must not slide the ciphertext slot onto the
    // neighbouring one. Reading `plugin_id` here would decrypt to garbage or
    // fail, and every source would look like it had a corrupt credential.
    assert_ne!(
        loaded.encrypted_secret.as_deref(),
        Some(loaded.source.plugin_id.as_str())
    );
    assert!(vault.decrypt(&loaded.source.plugin_id, "source-a").is_err());
    assert!(vault.decrypt(&encrypted, "source-b").is_err());
    let cleared = store.save_source(loaded.source, None)?;
    assert!(!cleared.has_secret);
    assert!(store
        .source("source-a")?
        .unwrap()
        .encrypted_secret
        .is_none());
    // Even an empty Some must not be silently transformed or coalesced.
    store.save_source(cleared, Some(String::new()))?;
    let loaded = store.source("source-a")?.unwrap();
    assert!(loaded.source.has_secret);
    assert_eq!(loaded.encrypted_secret.as_deref(), Some(""));
    assert!(store.delete_source("source-a")?);
    assert!(!store.delete_source("source-a")?);
    assert!(store.sources()?.is_empty());
    drop(store);
    assert!(Store::open(&path)?.sources()?.is_empty());
    Ok(())
}

#[test]
fn source_upsert_failure_is_atomic_and_errors_do_not_leak_values() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path)?;
    let original =
        store.save_source(source_fixture("source-a"), Some("opaque-ciphertext".into()))?;
    let inspection = Connection::open(&path)?;
    inspection.execute_batch(
        "CREATE TRIGGER reject_source_update BEFORE UPDATE ON sources
         BEGIN SELECT RAISE(ABORT, 'fake-sensitive-trigger-detail'); END;",
    )?;
    let mut changed = original.clone();
    changed.name = "fake-sensitive-new-name".into();
    let error = store.save_source(changed, None).unwrap_err();
    let message = format!("{error:#}");
    assert!(!message.contains("fake-sensitive"));
    let loaded = store.source("source-a")?.unwrap();
    assert_eq!(
        serde_json::to_value(loaded.source)?,
        serde_json::to_value(original)?
    );
    assert_eq!(
        loaded.encrypted_secret.as_deref(),
        Some("opaque-ciphertext")
    );
    inspection.execute_batch("DROP TRIGGER reject_source_update;")?;
    let mut invalid = source_fixture("new-source");
    invalid.updated_at = u64::MAX;
    assert!(store.save_source(invalid, None).is_err());
    assert!(store.source("new-source")?.is_none());
    // Bound SQL parameters keep names/IDs inert.
    let id = "source'; DROP TABLE sources; --";
    store.save_source(source_fixture(id), None)?;
    assert_eq!(store.source(id)?.unwrap().source.id, id);
    assert_eq!(store.sources()?.len(), 2);
    Ok(())
}

#[test]
fn conditional_source_updates_commit_and_return_the_written_snapshot() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path)?;
    store.save_source(source_fixture("source-a"), Some("ciphertext-a".into()))?;
    let expected = store.source("source-a")?.unwrap();
    let mut edited = expected.source.clone();
    edited.name = "edited".into();
    edited.enabled = false;
    edited.updated_at += 1;
    let saved = store
        .save_source_if_current(&expected, edited, None)?
        .expect("matching update must succeed");
    assert!(!saved.has_secret);
    let current = store.source("source-a")?.unwrap();
    assert_eq!(
        serde_json::to_value(&current.source)?,
        serde_json::to_value(&saved)?
    );
    assert!(current.encrypted_secret.is_none());
    let models = vec!["discovered-model".into()];
    let updated = store
        .update_models_if_current(&current, models.clone())?
        .expect("matching model update must succeed");
    assert_eq!(updated.models, models);
    assert_eq!(updated.name, saved.name);
    assert_eq!(updated.enabled, saved.enabled);
    assert_eq!(updated.is_demo, saved.is_demo);
    assert_eq!(updated.status, saved.status);
    let current = store.source("source-a")?.unwrap();
    assert_eq!(
        serde_json::to_value(&current.source)?,
        serde_json::to_value(&updated)?
    );
    assert!(store.set_source_status_if_current(&current, "verified", Some("test_code"))?);
    let current = store.source("source-a")?.unwrap();
    assert_eq!(current.source.status, "verified");
    assert_eq!(current.source.last_error.as_deref(), Some("test_code"));
    assert!(current.source.is_demo);
    assert!(!current.source.enabled);
    assert!(store.set_source_status_if_current(&current, "ready", None)?);
    drop(store);
    let reopened = Store::open(&path)?;
    let current = reopened.source("source-a")?.unwrap();
    assert_eq!(current.source.models, models);
    assert_eq!(current.source.status, "ready");
    assert!(current.source.last_error.is_none());
    assert!(current.encrypted_secret.is_none());
    Ok(())
}

#[test]
fn late_model_results_cannot_undo_disable_rotation_or_deletion() -> Result<()> {
    for change in ["disable", "rotate", "delete"] {
        let dir = tempdir()?;
        let path = dir.path().join("gateway.db");
        let store = Store::open(&path)?;
        let editor = Store::open(&path)?;
        store.save_source(source_fixture("source-a"), Some("ciphertext-a".into()))?;
        let expected = store.source("source-a")?.unwrap();
        match change {
            "disable" => {
                let mut changed = expected.source.clone();
                changed.enabled = false;
                // Keep timestamp unchanged: comparison must include all fields.
                editor.save_source(changed, expected.encrypted_secret.clone())?;
            }
            "rotate" => {
                // Source DTO (including timestamp/has_secret) remains identical.
                editor.save_source(expected.source.clone(), Some("ciphertext-b".into()))?;
            }
            _ => {
                editor.delete_source("source-a")?;
            }
        }
        assert!(store
            .update_models_if_current(&expected, vec!["late-model".into()])?
            .is_none());
        let current = store.source("source-a")?;
        if change == "delete" {
            assert!(current.is_none());
        } else {
            let current = current.unwrap();
            assert_eq!(current.source.models, expected.source.models);
            assert_eq!(current.source.enabled, change != "disable");
            assert_eq!(
                current.encrypted_secret.as_deref(),
                Some(if change == "rotate" {
                    "ciphertext-b"
                } else {
                    "ciphertext-a"
                })
            );
        }
    }
    Ok(())
}

#[test]
fn conditional_save_rejects_stale_credentials_and_never_resurrects_deleted_sources() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path)?;
    let editor = Store::open(&path)?;
    store.save_source(source_fixture("source-a"), Some("ciphertext-a".into()))?;
    let expected = store.source("source-a")?.unwrap();
    editor.save_source(expected.source.clone(), Some("ciphertext-b".into()))?;
    let mut delayed = expected.source.clone();
    delayed.name = "late update".into();
    assert!(store
        .save_source_if_current(
            &expected,
            delayed.clone(),
            expected.encrypted_secret.clone()
        )?
        .is_none());
    assert_eq!(
        store
            .source("source-a")?
            .unwrap()
            .encrypted_secret
            .as_deref(),
        Some("ciphertext-b")
    );
    let current = store.source("source-a")?.unwrap();
    let mut other_id = current.source.clone();
    other_id.id = "another-source".into();
    assert!(store
        .save_source_if_current(&current, other_id, None)
        .is_err());
    assert!(store.source("another-source")?.is_none());
    editor.delete_source("source-a")?;
    assert!(store
        .save_source_if_current(&current, delayed, Some("ciphertext-b".into()))?
        .is_none());
    assert!(store.update_models_if_current(&current, vec![])?.is_none());
    assert!(!store.set_source_status_if_current(&current, "verified", None)?);
    assert!(store.sources()?.is_empty());
    Ok(())
}

#[test]
fn conditional_updates_compare_every_source_field_and_the_encrypted_secret() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("gateway.db"))?;
    store.save_source(source_fixture("source-a"), Some("ciphertext-a".into()))?;
    let baseline = store.source("source-a")?.unwrap();
    let source_json = serde_json::to_value(&baseline.source)?;
    for (field, value) in [
        ("id", serde_json::json!("other-source")),
        ("name", serde_json::json!("edited")),
        ("base_url", serde_json::json!("https://other.invalid/v1")),
        ("auth_kind", serde_json::json!("none")),
        ("enabled", serde_json::json!(false)),
        ("allow_private", serde_json::json!(true)),
        ("is_demo", serde_json::json!(false)),
        ("models", serde_json::json!(["edited-model"])),
        ("has_secret", serde_json::json!(false)),
        ("status", serde_json::json!("edited")),
        ("last_error", serde_json::json!("edited_error")),
        ("updated_at", serde_json::json!(999)),
    ] {
        let mut stale_json = source_json.clone();
        stale_json[field] = value;
        let expected = gateway_domain::SourceRecord {
            source: serde_json::from_value(stale_json)?,
            encrypted_secret: baseline.encrypted_secret.clone(),
        };
        assert!(
            !store.set_source_status_if_current(&expected, "verified", None)?,
            "field: {field}"
        );
        assert!(
            store.update_models_if_current(&expected, vec![])?.is_none(),
            "field: {field}"
        );
        assert!(
            store
                .save_source_if_current(&expected, expected.source.clone(), None)?
                .is_none(),
            "field: {field}"
        );
    }
    let expected = gateway_domain::SourceRecord {
        source: baseline.source.clone(),
        encrypted_secret: Some("different-ciphertext".into()),
    };
    assert!(!store.set_source_status_if_current(&expected, "verified", None)?);
    assert_eq!(
        serde_json::to_value(store.source("source-a")?.unwrap().source)?,
        source_json
    );
    Ok(())
}

#[test]
fn late_status_result_cannot_verify_an_edited_configuration() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path)?;
    let editor = Store::open(&path)?;
    store.save_source(source_fixture("source-a"), Some("ciphertext-a".into()))?;
    let expected = store.source("source-a")?.unwrap();
    let mut edited = expected.source.clone();
    edited.base_url = "https://edited.invalid/v1".into();
    editor.save_source(edited.clone(), expected.encrypted_secret.clone())?;
    assert!(!store.set_source_status_if_current(&expected, "verified", None)?);
    let current = store.source("source-a")?.unwrap();
    assert_eq!(
        serde_json::to_value(current.source)?,
        serde_json::to_value(edited)?
    );
    assert_eq!(current.encrypted_secret, expected.encrypted_secret);
    Ok(())
}

#[test]
fn competing_conditional_writes_allow_only_one_snapshot_winner() -> Result<()> {
    use std::sync::Barrier;
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path)?;
    store.save_source(source_fixture("source-a"), Some("ciphertext-a".into()))?;
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for index in 0..2 {
        let connection = Store::open(&path)?;
        let expected = connection.source("source-a")?.unwrap();
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || -> Result<_> {
            let mut updated = expected.source.clone();
            updated.name = format!("writer-{index}");
            barrier.wait();
            connection.save_source_if_current(&expected, updated, expected.encrypted_secret.clone())
        }));
    }
    let results: Vec<_> = handles
        .into_iter()
        .map(|thread| thread.join().expect("conditional writer panicked"))
        .collect::<Result<_>>()?;
    let winners: Vec<_> = results.into_iter().flatten().collect();
    assert_eq!(winners.len(), 1);
    assert_eq!(
        serde_json::to_value(&winners[0])?,
        serde_json::to_value(store.source("source-a")?.unwrap().source)?
    );
    Ok(())
}

#[test]
fn key_creation_rotation_disable_reenable_and_deletion_survive_restart() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path)?;
    let (created, token) = store.create_key("client ' label")?;
    let (other, other_token) = store.create_key("other")?;
    assert_ne!(token, other_token);
    assert_ne!(created.id, other.id);
    assert_eq!(token.len(), 47);
    assert!(created.enabled);
    assert!(token.starts_with(&created.prefix));
    assert!(created.prefix.len() < token.len());
    assert!(store.verify_key(&token)?);
    for bad in [
        "",
        "gwk_",
        "unrecognized-token",
        &created.prefix,
        &format!(" {token}"),
    ] {
        assert!(!store.verify_key(bad)?);
    }
    let mut altered = token.clone().into_bytes();
    altered[46] = if altered[46] == b'A' { b'B' } else { b'A' };
    assert!(!store.verify_key(std::str::from_utf8(&altered)?)?);
    assert_eq!(store.keys()?.len(), 2);
    drop(store);

    let store = Store::open(&path)?;
    assert!(store.verify_key(&token)?);
    let (rotated, replacement) = store.rotate_key(&created.id)?.unwrap();
    assert_eq!(rotated.id, created.id);
    assert_eq!(rotated.label, created.label);
    assert_eq!(rotated.created_at, created.created_at);
    assert_ne!(replacement, token);
    assert!(!store.verify_key(&token)?);
    assert!(store.verify_key(&replacement)?);
    assert!(store.verify_key(&other_token)?);
    assert!(store.set_key_enabled(&created.id, false)?);
    assert!(!store.verify_key(&replacement)?);
    // Rotating a revoked key must not silently re-enable it.
    let (disabled, newest) = store.rotate_key(&created.id)?.unwrap();
    assert!(!disabled.enabled);
    assert!(!store.verify_key(&newest)?);
    assert!(!store.verify_key(&replacement)?);
    assert!(store.set_key_enabled(&created.id, true)?);
    assert!(store.verify_key(&newest)?);
    assert!(!store.verify_key(&replacement)?);
    assert!(store.rotate_key("missing")?.is_none());
    assert!(!store.set_key_enabled("missing", false)?);
    assert!(!store.delete_key("missing")?);
    drop(store);

    let store = Store::open(&path)?;
    assert!(!store.verify_key(&token)?);
    assert!(!store.verify_key(&replacement)?);
    assert!(store.verify_key(&newest)?);
    assert!(store.delete_key(&created.id)?);
    assert!(!store.verify_key(&newest)?);
    assert_eq!(store.keys()?.len(), 1);
    drop(store);
    let store = Store::open(&path)?;
    assert!(!store.verify_key(&newest)?);
    assert!(store.verify_key(&other_token)?);
    Ok(())
}

#[test]
fn failed_rotation_keeps_previous_token_and_hides_database_details() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path)?;
    let (key, token) = store.create_key("rotation")?;
    let inspection = Connection::open(&path)?;
    inspection.execute_batch(
        "CREATE TRIGGER reject_key_update BEFORE UPDATE ON access_keys
         BEGIN SELECT RAISE(ABORT, 'fake-secret-database-detail'); END;",
    )?;
    let error = store.rotate_key(&key.id).unwrap_err();
    assert!(!format!("{error:#}").contains("fake-secret"));
    assert!(!format!("{error:#}").contains(&token));
    assert!(store.verify_key(&token)?);
    assert_eq!(store.keys()?[0].prefix, key.prefix);
    Ok(())
}

#[test]
fn database_and_wal_never_contain_raw_tokens_or_upstream_credentials() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path)?;
    let inspection = Connection::open(&path)?;
    let vault = Vault::open(&dir.path().join("vault.key"))?;
    let secret = "fake-upstream-plaintext-sentinel-6ad6712f";
    let encrypted = vault.encrypt(secret, "source-a")?;
    store.save_source(source_fixture("source-a"), Some(encrypted.clone()))?;
    let (key, token) = store.create_key("test client")?;
    let digest: Vec<u8> = inspection.query_row(
        "SELECT token_hash FROM access_keys WHERE id = ?1",
        [&key.id],
        |row| row.get(0),
    )?;
    assert_eq!(digest.len(), 32);
    assert_ne!(digest, Sha256::digest(token.as_bytes()).to_vec());
    let mut expected = Sha256::new();
    expected.update(b"gateway/access-token/v1\0");
    expected.update(token.as_bytes());
    assert_eq!(digest, expected.finalize().to_vec());
    let dto = serde_json::to_string(&store.sources()?)?;
    assert!(!dto.contains(secret));
    assert!(!dto.contains(&encrypted));
    assert!(!serde_json::to_string(&store.keys()?)?.contains(&token));
    let (_, replacement) = store.rotate_key(&key.id)?.unwrap();
    store.record(&request_fixture("request-a", 1))?;
    assert_no_plaintext_in_files(dir.path(), &[secret, &token, &replacement])?;
    drop(inspection);
    drop(store);
    assert_no_plaintext_in_files(dir.path(), &[secret, &token, &replacement])?;
    let reopened = Store::open(&path)?;
    assert!(reopened.verify_key(&replacement)?);
    assert!(!reopened.verify_key(&token)?);
    Ok(())
}

fn assert_no_plaintext_in_files(dir: &Path, secrets: &[&str]) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let bytes = fs::read(entry.path())?;
            for secret in secrets {
                assert!(
                    !bytes
                        .windows(secret.len())
                        .any(|part| part == secret.as_bytes()),
                    "a data file contains a plaintext credential"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn request_history_is_metadata_only_latest_200_and_persists_after_source_delete() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Store::open(&path)?;
    store.save_source(source_fixture("source-a"), None)?;
    for index in (0..205).rev() {
        store.record(&request_fixture(&format!("request-{index:03}"), index))?;
    }
    let records = store.requests()?;
    assert_eq!(records.len(), 200);
    assert_eq!(records[0].id, "request-204");
    assert_eq!(records[199].id, "request-005");
    assert_eq!(
        serde_json::to_value(&records[0])?,
        serde_json::to_value(request_fixture("request-204", 204))?
    );
    let mut metadata = request_fixture("metadata-only", 205);
    metadata.error_code = Some("upstream_unavailable".into());
    metadata.status = "error".into();
    metadata.status_code = 502;
    metadata.stream = false;
    metadata.ttfb_ms = None;
    metadata.usage = Usage::default();
    store.record(&metadata)?;
    let duplicate = store.record(&metadata).unwrap_err();
    assert!(!format!("{duplicate:#}").contains("metadata-only"));
    let tied = request_fixture("same-time-inserted-later", 205);
    store.record(&tied)?;
    store.delete_source("source-a")?;
    drop(store);
    let store = Store::open(&path)?;
    let records = store.requests()?;
    assert_eq!(records.len(), 200);
    assert_eq!(records[0].id, tied.id);
    assert_eq!(
        serde_json::to_value(&records[1])?,
        serde_json::to_value(&metadata)?
    );
    let inspection = Connection::open(&path)?;
    let mut columns = inspection.prepare("PRAGMA table_info(requests)")?;
    let columns = columns
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(
        columns,
        vec![
            "id",
            "source_id",
            "model",
            "status",
            "status_code",
            "error_code",
            "stream",
            "ttfb_ms",
            "duration_ms",
            "input_tokens",
            "output_tokens",
            "total_tokens",
            "created_at",
            // Attribution only: an opaque key id, still no prompt or body.
            "key_id",
            // Caller labels, then the cache counters and the convention they
            // were reported under. No prompt text, body or credential.
            "purpose",
            "agent",
            "cache_read_tokens",
            "cache_write_tokens",
            "prompt_includes_cache",
            // Money, settled once per request; still no prompt or body.
            "cost_usd",
            // The thinking share of output_tokens when the vendor splits it out.
            "reasoning_tokens",
        ]
    );
    let mut invalid = request_fixture("invalid", 206);
    invalid.usage.total_tokens = Some(u64::MAX);
    assert!(store.record(&invalid).is_err());
    assert_eq!(store.requests()?[0].id, tied.id);
    Ok(())
}

#[test]
fn store_is_send_sync_and_cross_connection_revocation_is_immediate() -> Result<()> {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Store>();
    let dir = tempdir()?;
    let path = dir.path().join("gateway.db");
    let store = Arc::new(Store::open(&path)?);
    let other = Store::open(&path)?;
    let handles: Vec<_> = (0..8)
        .map(|index| {
            let store = Arc::clone(&store);
            std::thread::spawn(move || -> Result<_> {
                store.save_source(source_fixture(&format!("source-{index}")), None)?;
                store.record(&request_fixture(&format!("request-{index}"), index))?;
                store.create_key(&format!("client-{index}"))
            })
        })
        .collect();
    let keys: Vec<_> = handles
        .into_iter()
        .map(|thread| thread.join().expect("store thread panicked"))
        .collect::<Result<_>>()?;
    assert_eq!(other.sources()?.len(), 8);
    assert_eq!(other.requests()?.len(), 8);
    assert_eq!(other.keys()?.len(), 8);
    assert_eq!(
        keys.iter()
            .map(|(_, raw)| raw)
            .collect::<HashSet<_>>()
            .len(),
        8
    );
    let (key, raw) = &keys[0];
    assert!(other.verify_key(raw)?);
    let (_, replacement) = store.rotate_key(&key.id)?.unwrap();
    assert!(!other.verify_key(raw)?);
    assert!(other.verify_key(&replacement)?);
    other.set_key_enabled(&key.id, false)?;
    assert!(!store.verify_key(&replacement)?);
    other.delete_key(&key.id)?;
    assert!(!store.verify_key(&replacement)?);
    Ok(())
}

/// A database from the withdrawn key-limits build recorded user_version=5 with
/// a different migration 005, so it never gained `requests.key_id`. Opening it
/// must repair the attribution schema without rewriting migration history and
/// without touching obsolete key-limits artifacts or existing rows.
#[test]
fn withdrawn_key_limits_v5_database_is_repaired_forward() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("legacy.db");
    let connection = Connection::open(&path)?;
    // Schema produced by the withdrawn build: migrations 001-004, then its own
    // same-numbered 005 (key limits instead of request attribution).
    for migration in [
        include_str!("../migrations/001_initial.sql"),
        include_str!("../migrations/002_verification.sql"),
        include_str!("../migrations/003_source_plugin.sql"),
        include_str!("../migrations/004_plugin_execution.sql"),
    ] {
        connection.execute_batch(migration)?;
    }
    connection.execute_batch(
        "ALTER TABLE access_keys ADD COLUMN per_minute INTEGER;
         ALTER TABLE access_keys ADD COLUMN per_day INTEGER;
         CREATE TABLE key_daily_usage (
             key_id TEXT PRIMARY KEY,
             day TEXT NOT NULL,
             units INTEGER NOT NULL DEFAULT 0
         );
         PRAGMA user_version = 5;",
    )?;
    connection.execute(
        "INSERT INTO sources (id, name, base_url, auth_kind, enabled, allow_private, is_demo,
            models, encrypted_secret, status, last_error, updated_at, plugin_id)
         VALUES ('legacy', 'legacy', 'https://example.invalid/v1', 'bearer', 1, 0, 1, '[]',
            NULL, 'configured', NULL, 1, 'openai-compatible')",
        [],
    )?;
    connection.execute(
        "INSERT INTO requests (id, source_id, model, status, status_code, stream, duration_ms,
            created_at)
         VALUES ('req_legacy', 'legacy', 'test-model', 'completed', 200, 0, 5, 7)",
        [],
    )?;
    drop(connection);

    let store = Store::open(&path)?;
    let inspection = Connection::open(&path)?;
    // The legacy database migrates forward like any other: the newer
    // migrations (006+) run normally, and the introspection repair only fills
    // the attribution gap that its same-numbered 005 left behind.
    assert_eq!(
        inspection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?,
        crate::migrations::SCHEMA_VERSION
    );
    let columns: Vec<String> = inspection
        .prepare("SELECT name FROM pragma_table_info('requests')")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    assert!(columns.iter().any(|name| name == "key_id"));
    assert!(inspection
        .query_row(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'requests_by_key'",
            [],
            |row| row.get::<_, String>(0)
        )
        .is_ok());
    // Obsolete key-limits artifacts are preserved, not silently destroyed.
    assert!(inspection
        .query_row(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'key_daily_usage'",
            [],
            |row| row.get::<_, String>(0)
        )
        .is_ok());
    assert_eq!(store.requests()?[0].id, "req_legacy");
    // The repaired schema accepts attributed records.
    let mut record = request_fixture("req_new", 8);
    record.key_id = Some("key_old".into());
    store.record(&record)?;
    assert_eq!(
        inspection.query_row(
            "SELECT key_id FROM requests WHERE id = 'req_new'",
            [],
            |row| row.get::<_, String>(0)
        )?,
        "key_old"
    );
    Ok(())
}

/// Subscription accounts: metadata + vault pointer storage, connection linkage,
/// renewal state and the unlink-before-delete rule.
#[test]
fn subscription_accounts_store_link_and_renew() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("gateway.db"))?;
    store.save_source(source_fixture("source-a"), None)?;
    store.save_source(source_fixture("source-b"), None)?;
    let account = gateway_domain::SubscriptionAccount {
        id: "sub_1".into(),
        platform: gateway_domain::PLATFORM_OAUTH2.into(),
        name: "订阅账号".into(),
        status: "unknown".into(),
        expires_at: None,
        last_refresh_at: None,
        last_refresh_error: None,
        linked_sources: 0,
        linked_source_ids: Vec::new(),
        created_at: 1,
        updated_at: 1,
    };
    store.create_subscription(&account, "ciphertext-v1".into())?;
    assert_eq!(store.subscription_accounts()?[0].id, "sub_1");

    // G6: an account backs Provider connections now. The legacy source pool is
    // retained as audit data and no longer defines the linked count.
    store.create_provider_connection(&connection_fixture("pc_a", Some("sub_1")), None)?;
    store.create_provider_connection(&connection_fixture("pc_b", Some("sub_1")), None)?;
    let linked = store.subscription_accounts()?;
    assert_eq!(linked[0].linked_sources, 2);
    assert_eq!(linked[0].linked_source_ids, vec!["pc_a", "pc_b"]);
    assert_eq!(
        store.subscription_linked_sources("sub_1")?,
        vec!["pc_a".to_owned(), "pc_b".to_owned()]
    );

    store.save_subscription_renewal("sub_1", "ciphertext-v2".into(), Some(99), "active", None)?;
    let (renewed, ciphertext) = store.subscription_credential("sub_1")?.unwrap();
    assert_eq!(ciphertext, "ciphertext-v2");
    assert_eq!(renewed.status, "active");
    assert_eq!(renewed.expires_at, Some(99));

    // Re-importing the same account replaces the credential in place, so the
    // connections above keep a live reference, and the status is unproven again.
    assert!(store.replace_subscription_credential("sub_1", "ciphertext-v3".into(), Some(100))?);
    assert!(!store.replace_subscription_credential("sub_missing", "x".into(), None)?);
    let (replaced, ciphertext) = store.subscription_credential("sub_1")?.unwrap();
    assert_eq!(ciphertext, "ciphertext-v3");
    assert_eq!(replaced.status, "unknown");
    assert_eq!(replaced.expires_at, Some(100));
    assert_eq!(store.subscription_accounts()?[0].linked_sources, 2);

    // A late package result must not replace credentials imported while it ran.
    assert!(!store.save_package_rotation("sub_1", "ciphertext-v2", "stale", Some(50))?);
    let (unchanged, ciphertext) = store.subscription_credential("sub_1")?.unwrap();
    assert_eq!(ciphertext, "ciphertext-v3");
    assert_eq!(unchanged.updated_at, replaced.updated_at);
    assert_eq!(unchanged.expires_at, Some(100));
    assert!(store.save_package_rotation("sub_1", "ciphertext-v3", "ciphertext-v4", Some(101))?);
    let (rotated, ciphertext) = store.subscription_credential("sub_1")?.unwrap();
    assert_eq!(ciphertext, "ciphertext-v4");
    assert_eq!(rotated.expires_at, Some(101));
    assert!(rotated.updated_at > replaced.updated_at);

    // Deleting an account clears its connection references; the connections and
    // every legacy row stay in place.
    store.delete_subscription("sub_1")?;
    assert!(store.subscription_accounts()?.is_empty());
    for id in ["pc_a", "pc_b"] {
        let connection = store.provider_connection(id)?.unwrap();
        assert!(
            connection.credential_ref.is_none(),
            "{id} kept a dangling ref"
        );
    }
    assert_eq!(store.sources()?.len(), 2);
    Ok(())
}

/// Appending an account is idempotent and keeps the operator's order.
///
/// The login path used to read the pool, push, and write the whole list back;
/// two concurrent logins could each read the same list and the later write
/// silently dropped the earlier account. The append is one transaction.
#[test]
fn appending_a_source_account_is_atomic_and_idempotent() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("gateway.db"))?;
    let mut source = source_fixture("source-a");
    source.auth_kind = AuthKind::None;
    store.save_source(source, None)?;
    for id in ["sub_a", "sub_b"] {
        store.create_subscription(
            &gateway_domain::SubscriptionAccount {
                id: id.into(),
                platform: gateway_domain::PLATFORM_STATIC.into(),
                name: id.into(),
                status: "active".into(),
                expires_at: None,
                last_refresh_at: None,
                last_refresh_error: None,
                linked_sources: 0,
                linked_source_ids: Vec::new(),
                created_at: 1,
                updated_at: 1,
            },
            "ciphertext".into(),
        )?;
    }
    assert!(store.append_source_account("source-a", "sub_a")?);
    assert!(
        !store.append_source_account("source-a", "sub_a")?,
        "a repeated append must be a no-op"
    );
    assert!(store.append_source_account("source-a", "sub_b")?);
    assert_eq!(
        store.source_accounts("source-a")?,
        vec!["sub_a".to_owned(), "sub_b".to_owned()],
        "append order is attempt order"
    );
    assert_eq!(
        store.source("source-a")?.unwrap().source.auth_kind,
        AuthKind::Bearer,
        "an account-backed source presents a bearer credential"
    );
    Ok(())
}

#[test]
fn reasoning_tokens_round_trip_and_stay_null_when_the_upstream_stays_silent() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("data").join("gateway.db"))?;
    let mut thinking = request_fixture("req-thinking", 1);
    thinking.usage.reasoning_tokens = Some(4);
    store.record(&thinking)?;
    store.record(&request_fixture("req-plain", 2))?;

    let rows = store.requests()?;
    assert_eq!(rows.len(), 2);
    // Newest first, as the console reads them.
    assert_eq!(rows[0].id, "req-plain");
    // A row whose upstream never split thinking stays None — not Some(0).
    assert_eq!(rows[0].usage.reasoning_tokens, None);
    assert_eq!(rows[1].usage.reasoning_tokens, Some(4));
    // The full-retention read used by the CSV export carries it too.
    assert_eq!(store.requests_all()?[1].usage.reasoning_tokens, Some(4));
    Ok(())
}

#[test]
fn usage_weights_decay_with_age_and_skip_rows_without_counts() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("data").join("gateway.db"))?;
    let now: u64 = 10_000_000;
    let mut recent = request_fixture("r_recent", now - 1_000);
    recent.usage = Usage { input_tokens: Some(40), output_tokens: Some(10), total_tokens: Some(50), ..Default::default() };
    let mut old = request_fixture("r_old", now - 60_000);
    old.usage = Usage { input_tokens: Some(40), output_tokens: Some(10), total_tokens: Some(50), ..Default::default() };
    let mut empty = request_fixture("r_empty", now - 1_000);
    empty.usage = Usage::default();
    store.record(&recent)?;
    store.record(&old)?;
    store.record(&empty)?;
    let weights = store.usage_weights(now, 3_600_000, 60_000)?;
    assert_eq!(weights.len(), 1, "one (source, model) pair: {weights:?}");
    let weight = weights[0].weight;
    // 50 tokens now-at-1s (~0.99) plus 50 an hour ago (0.5^60 ~ 0.5), only
    // within a 1 minute half-life: the recent row dominates, and the row with
    // no counts contributes nothing rather than a guessed zero weight entry.
    let expected = 50.0 * 0.5_f64.powf(1.0 / 60.0) + 50.0 * 0.5;
    assert!((weight - expected).abs() < 0.05, "weight {weight}, expected {expected}");
    Ok(())
}

#[test]
fn speed_samples_use_decode_time_and_ignore_failed_or_unmeasured_rows() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("data").join("gateway.db"))?;
    let now: u64 = 50_000_000;
    let mut fast = request_fixture("r_fast", now - 1_000);
    fast.status = "success".into();
    fast.ttfb_ms = Some(100);
    fast.duration_ms = 600;
    fast.usage = Usage { output_tokens: Some(100), ..Default::default() };
    let mut okay = request_fixture("r_okay", now - 1_000);
    okay.status = "success".into();
    okay.ttfb_ms = Some(300);
    okay.duration_ms = 2_300;
    okay.usage = Usage { output_tokens: Some(100), ..Default::default() };
    let mut failed = request_fixture("r_failed", now - 1_000);
    failed.status = "error".into();
    let mut unmeasured = request_fixture("r_unmeasured", now - 1_000);
    unmeasured.status = "success".into();
    unmeasured.usage = Usage::default();
    for row in [&fast, &okay, &failed, &unmeasured] { store.record(row)?; }
    let samples = store.speed_samples(now, 3_600_000, 20 * 60_000)?;
    assert_eq!(samples.len(), 1, "one model: {samples:?}");
    let sample = &samples[0];
    // Decode time = duration - ttfb: 500 ms for 100 tokens (200/s) and 2000 ms for 100 (50/s).
    // The failed row is a failure, not a speed; the unmeasured row adds no tokens.
    assert!(sample.samples == 3, "three successful streamed rows: {}", sample.samples);
    // The unmeasured row has no ttfb: it contributes to neither average.
    assert!(sample.decode_tps.unwrap() > 100.0 && sample.decode_tps.unwrap() < 140.0, "{sample:?}");
    assert!(sample.ttft_ms.unwrap() > 100.0 && sample.ttft_ms.unwrap() < 300.0, "{sample:?}");
    Ok(())
}

#[test]
fn last_used_order_breaks_millisecond_ties_by_insertion() -> anyhow::Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("last-used.db"))?;
    let record = |id: &str, source: &str, created_at: u64| gateway_domain::RequestRecord {
        id: id.into(),
        source_id: source.into(),
        model: "m".into(),
        key_id: None,
        status: "success".into(),
        status_code: 200,
        error_code: None,
        stream: false,
        ttfb_ms: None,
        duration_ms: 1,
        usage: gateway_domain::Usage::default(),
        purpose: None,
        agent: None,
        cost_usd: None,
        created_at,
    };
    // Two different connections succeed inside the same millisecond: the later
    // insert must rank newer, or `rotate` falls back to the listed order.
    store.record(&record("req_a", "pc_a", 10))?;
    store.record(&record("req_b", "pc_b", 10))?;
    let last = store.last_used_by_connection()?;
    assert!(
        last["pc_b"] > last["pc_a"],
        "later insert must rank newer: {:?}",
        last
    );
    // A newer timestamp still outranks an older one with a bigger rowid.
    store.record(&record("req_a2", "pc_a", 20))?;
    let last = store.last_used_by_connection()?;
    assert!(last["pc_a"] > last["pc_b"], "{:?}", last);
    Ok(())
}
