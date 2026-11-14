use gateway_plugin_api::{PluginHealthStatus, API_VERSION};
use gateway_plugin_registry::{
    default_plugin_id, load_manifest_dir_lenient, openai_compatible, openai_compatible_descriptor,
    PluginCatalog, PluginRegistration, RegistryError,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

const VALID: &str = r#"
id = "demo"
version = "1.2.3"
api_version = 1
adapter_kind = "openai_compatible"
[name]
default = "Demo plugin"
[capabilities]
chat = true
streaming = true
"#;

fn write_manifest(root: &Path, directory: &str, text: &str) -> PathBuf {
    let directory = root.join(directory);
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("plugin.toml");
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn builtin_is_valid_and_describes_no_credential_values() {
    let catalog = PluginCatalog::with_builtins();
    catalog.validate().unwrap();
    let registration = catalog.get(default_plugin_id()).unwrap();
    assert_eq!(registration.descriptor, openai_compatible_descriptor());
    assert_eq!(registration.descriptor.api_version, API_VERSION);
    assert!(registration.source.is_none());
    assert!(registration.descriptor.auth_schema.fields[0].sensitive);
    assert!(!registration.descriptor.capabilities.logs_sensitive_data);
    assert_eq!(
        catalog.ids().map(|id| id.as_str()).collect::<Vec<_>>(),
        [default_plugin_id()]
    );
    assert_eq!(catalog.summary().registered, 1);
    assert_eq!(catalog.health().status, PluginHealthStatus::Healthy);
    assert!(catalog.get("no-such-plugin").is_none());
    assert!(!catalog.is_empty());
}

#[test]
fn duplicate_id_does_not_replace_existing_registration() {
    let mut catalog = PluginCatalog::with_builtins();
    let original = catalog.get(default_plugin_id()).unwrap().clone();
    let mut replacement = openai_compatible();
    replacement.descriptor.version = "2.0.0".into();
    assert!(matches!(
        catalog.register(replacement),
        Err(RegistryError::DuplicateId { .. })
    ));
    assert_eq!(catalog.get(default_plugin_id()), Some(&original));
}

#[test]
fn bad_file_is_skipped_without_losing_good_files_or_leaking_input() {
    let directory = tempfile::tempdir().unwrap();
    write_manifest(directory.path(), "a-valid", VALID);
    let bad_path = write_manifest(directory.path(), "b-bad", "api_key = \"secret-do-not-echo");
    // Only exact plugin.toml files are interpreted as plugin metadata.
    fs::write(directory.path().join("ignored.toml"), "not TOML").unwrap();

    let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
    assert!(catalog.get("demo").is_some());
    assert!(catalog.get(default_plugin_id()).is_some());
    assert_eq!(catalog.skipped().len(), 1);
    assert_eq!(catalog.skipped()[0].path, bad_path);
    assert_eq!(catalog.skipped()[0].reason, RegistryError::InvalidManifest);
    assert!(!format!("{catalog:?}").contains("secret-do-not-echo"));
    assert_eq!(catalog.summary().registered, 2);
    assert_eq!(catalog.summary().skipped, 1);
    assert_eq!(catalog.health().status, PluginHealthStatus::Degraded);
}

#[test]
fn unknown_api_is_skipped_and_typed_without_disabling_builtin() {
    let directory = tempfile::tempdir().unwrap();
    write_manifest(
        directory.path(),
        "future",
        &VALID.replace("api_version = 1", "api_version = 999"),
    );
    write_manifest(
        directory.path(),
        "valid",
        &VALID.replace("\"demo\"", "\"supported\""),
    );

    let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
    assert!(catalog.get("demo").is_none());
    assert!(catalog.get("supported").is_some());
    assert!(catalog.get(default_plugin_id()).is_some());
    assert_eq!(catalog.skipped().len(), 1);
    assert_eq!(
        catalog.skipped()[0].reason,
        RegistryError::UnsupportedApiVersion {
            found: 999,
            expected: API_VERSION
        }
    );
}

#[test]
fn invalid_versions_and_sensitive_logging_are_rejected_before_insertion() {
    for invalid in [
        {
            let mut descriptor = openai_compatible_descriptor();
            descriptor.id = gateway_plugin_api::PluginId::new("blank-version").unwrap();
            descriptor.version.clear();
            descriptor
        },
        {
            let mut descriptor = openai_compatible_descriptor();
            descriptor.id = gateway_plugin_api::PluginId::new("leaky-logs").unwrap();
            descriptor.log_fields = vec!["api_key-secret-value".into()];
            descriptor
        },
        {
            let mut descriptor = openai_compatible_descriptor();
            descriptor.id = gateway_plugin_api::PluginId::new("sensitive-logs").unwrap();
            descriptor.capabilities.logs_sensitive_data = true;
            descriptor
        },
    ] {
        let mut catalog = PluginCatalog::new();
        let error = catalog
            .register(PluginRegistration::new(invalid))
            .unwrap_err();
        assert_eq!(error, RegistryError::InvalidDescriptor);
        assert!(!format!("{error:?}").contains("secret-value"));
        assert_eq!(catalog.ids().count(), 0);
        assert!(catalog.is_empty());
    }
}

#[test]
fn duplicate_manifests_are_deterministic_and_cannot_override_builtin() {
    let directory = tempfile::tempdir().unwrap();
    let first = write_manifest(directory.path(), "a-first", VALID);
    write_manifest(
        directory.path(),
        "b-second",
        &VALID.replace("1.2.3", "2.0.0"),
    );
    write_manifest(
        directory.path(),
        "c-builtin",
        &VALID.replace("\"demo\"", &format!("\"{}\"", default_plugin_id())),
    );

    let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
    let registration = catalog.get("demo").unwrap();
    assert_eq!(registration.source.as_deref(), Some(first.as_path()));
    assert_eq!(registration.descriptor.version, "1.2.3");
    assert!(catalog.get(default_plugin_id()).unwrap().source.is_none());
    assert_eq!(catalog.skipped().len(), 2);
    assert!(catalog
        .skipped()
        .iter()
        .all(|entry| matches!(entry.reason, RegistryError::DuplicateId { .. })));
}

#[test]
fn credential_values_and_executable_settings_are_not_manifest_fields() {
    let directory = tempfile::tempdir().unwrap();
    write_manifest(
        directory.path(),
        "credentials",
        &format!("api_key = \"secret-value\"\n{VALID}"),
    );
    write_manifest(
        directory.path(),
        "executable",
        &format!("command = \"never-run\"\n{VALID}"),
    );

    let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
    assert_eq!(catalog.summary().registered, 1);
    assert_eq!(catalog.skipped().len(), 2);
    assert!(catalog
        .skipped()
        .iter()
        .all(|entry| entry.reason == RegistryError::InvalidManifest));
    let diagnostics = format!("{:?} {:?}", catalog.skipped(), catalog.health());
    assert!(!diagnostics.contains("secret-value"));
    assert!(!diagnostics.contains("never-run"));
}

#[test]
fn invalid_manifest_version_is_skipped_without_echoing_it() {
    let directory = tempfile::tempdir().unwrap();
    write_manifest(
        directory.path(),
        "bad-version",
        &VALID.replace("1.2.3", "secret-version-value"),
    );
    write_manifest(
        directory.path(),
        "good",
        &VALID.replace("\"demo\"", "\"valid\""),
    );

    let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
    assert!(catalog.get("demo").is_none());
    assert!(catalog.get("valid").is_some());
    assert_eq!(catalog.skipped().len(), 1);
    assert_eq!(
        catalog.skipped()[0].reason,
        RegistryError::InvalidDescriptor
    );
    assert!(!format!("{:?}", catalog.skipped()).contains("secret-version-value"));
}

#[test]
fn unavailable_root_is_an_error_not_healthy_empty_discovery() {
    let directory = tempfile::tempdir().unwrap();
    assert!(matches!(
        load_manifest_dir_lenient(directory.path().join("absent")),
        Err(RegistryError::Io { .. })
    ));
}

#[test]
fn oversized_manifest_is_refused_before_parsing() {
    let directory = tempfile::tempdir().unwrap();
    let mut text = VALID.replace("\"demo\"", "\"huge-plugin\"");
    text.push_str(&"#".repeat(300 * 1024));
    write_manifest(directory.path(), "huge", &text);

    let catalog = load_manifest_dir_lenient(directory.path()).unwrap();
    assert!(catalog.get("huge-plugin").is_none());
    assert_eq!(catalog.skipped().len(), 1);
    assert_eq!(catalog.skipped()[0].reason, RegistryError::ManifestTooLarge);
    assert_eq!(catalog.skipped_summaries()[0].code, "manifest_too_large");
}
