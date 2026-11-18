use super::*;
use crate::plugin_execution::MISSING_PLUGIN_IDENTITY;
use gateway_domain::{AuthKind, Source};
use std::collections::BTreeMap;
use tempfile::tempdir;

fn source(id: &str, plugin: &str) -> Source {
    Source {
        id: id.into(),
        name: "reconcile source".into(),
        base_url: "https://example.invalid/v1".into(),
        auth_kind: AuthKind::None,
        plugin_id: plugin.into(),
        provider_id: None,
        enabled: true,
        allow_private: false,
        is_demo: false,
        models: vec!["model-a".into()],
        has_secret: false,
        status: "configured".into(),
        last_error: None,
        updated_at: 1,
    }
}

fn revision(store: &Store, id: &str) -> u64 {
    store.probe_source(id).unwrap().unwrap().revision
}

fn identities(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(id, identity)| ((*id).to_owned(), (*identity).to_owned()))
        .collect()
}

#[test]
fn identical_identity_is_a_no_op_and_never_probes() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    store.save_source(source("s1", "p1"), None)?;
    let before = revision(&store, "s1");

    let catalog = identities(&[("p1", "exec-v1:aaa")]);
    assert_eq!(store.reconcile_plugin_execution(&catalog)?, 1);
    let invalidated_at = revision(&store, "s1");
    assert_eq!(invalidated_at, before + 1);

    // Repeated startup with the same manifest must not keep bumping the revision.
    assert_eq!(store.reconcile_plugin_execution(&catalog)?, 0);
    assert_eq!(revision(&store, "s1"), invalidated_at);
    assert_eq!(
        store.plugin_execution_identity("p1")?.as_deref(),
        Some("exec-v1:aaa")
    );
    // Reconciliation never enqueues verification work.
    assert!(store.verification_state("s1")?.batches.is_empty());
    Ok(())
}

#[test]
fn changed_identity_invalidates_only_the_bound_sources() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    store.save_source(source("s1", "p1"), None)?;
    store.save_source(source("s2", "p2"), None)?;
    store
        .reconcile_plugin_execution(&identities(&[("p1", "exec-v1:aaa"), ("p2", "exec-v1:bbb")]))?;
    let s1 = revision(&store, "s1");
    let s2 = revision(&store, "s2");

    // Only p1's executable semantics changed.
    let invalidated = store.reconcile_plugin_execution(&identities(&[
        ("p1", "exec-v1:changed"),
        ("p2", "exec-v1:bbb"),
    ]))?;
    assert_eq!(invalidated, 1);
    assert_eq!(revision(&store, "s1"), s1 + 1);
    assert_eq!(revision(&store, "s2"), s2);
    Ok(())
}

#[test]
fn missing_then_restored_plugin_invalidates_each_transition() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    store.save_source(source("s1", "p1"), None)?;
    store.reconcile_plugin_execution(&identities(&[("p1", "exec-v1:aaa")]))?;
    let ready = revision(&store, "s1");

    // Plugin disappears from the catalog: identity becomes the missing marker.
    assert_eq!(store.reconcile_plugin_execution(&BTreeMap::new())?, 1);
    let missing = revision(&store, "s1");
    assert_eq!(missing, ready + 1);
    assert_eq!(
        store.plugin_execution_identity("p1")?.as_deref(),
        Some(MISSING_PLUGIN_IDENTITY)
    );
    // Staying missing does not keep invalidating.
    assert_eq!(store.reconcile_plugin_execution(&BTreeMap::new())?, 0);
    assert_eq!(revision(&store, "s1"), missing);

    // Restoring it makes old results invalid again.
    assert_eq!(
        store.reconcile_plugin_execution(&identities(&[("p1", "exec-v1:aaa")]))?,
        1
    );
    assert_eq!(revision(&store, "s1"), missing + 1);
    Ok(())
}

#[test]
fn a_source_added_between_restarts_is_not_invalidated_again() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    store.reconcile_plugin_execution(&identities(&[("p1", "exec-v1:aaa")]))?;
    store.save_source(source("late", "p1"), None)?;
    let created = revision(&store, "late");
    // The plugin identity is already known, so a new source keeps its state.
    assert_eq!(
        store.reconcile_plugin_execution(&identities(&[("p1", "exec-v1:aaa")]))?,
        0
    );
    assert_eq!(revision(&store, "late"), created);
    Ok(())
}

#[test]
fn demo_sources_are_left_alone() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let mut demo = source("demo", "p1");
    demo.is_demo = true;
    demo.status = "demo".into();
    store.save_source(demo, None)?;
    let before = revision(&store, "demo");
    assert_eq!(
        store.reconcile_plugin_execution(&identities(&[("p1", "exec-v1:aaa")]))?,
        0
    );
    assert_eq!(revision(&store, "demo"), before);
    Ok(())
}

#[test]
fn rejects_an_empty_identity_instead_of_storing_it() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    assert!(store
        .reconcile_plugin_execution(&identities(&[("p1", "")]))
        .is_err());
    Ok(())
}
