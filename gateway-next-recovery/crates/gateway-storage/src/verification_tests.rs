use super::*;
use gateway_domain::{AuthKind, Source};
use std::sync::{Arc, Barrier};
use tempfile::tempdir;

fn source(id: &str, count: usize) -> Source {
    Source {
        id: id.into(),
        name: "test".into(),
        base_url: "https://example.invalid/v1".into(),
        auth_kind: AuthKind::Bearer,
        plugin_id: "openai-compatible".into(),
        provider_id: None,
        enabled: true,
        allow_private: false,
        is_demo: false,
        models: (0..count).map(|n| format!("model-{n}")).collect(),
        has_secret: false,
        status: "configured".into(),
        last_error: None,
        updated_at: 1,
    }
}
fn seed(store: &Store, id: &str, count: usize) -> Result<(u64, Vec<String>)> {
    let s = store.save_source(source(id, count), Some("ciphertext".into()))?;
    Ok((store.probe_source(id)?.unwrap().revision, s.models))
}
fn settings(store: &Store, id: &str, models: &[String]) -> Result<()> {
    store.set_verification_settings(
        id,
        &VerificationSettings {
            enabled: true,
            models: models.to_vec(),
        },
    )
}
fn check(job: &VerificationJob) -> ModelCheck {
    ModelCheck {
        source_id: job.source_id.clone(),
        model: job.model.clone(),
        revision: job.revision,
        status: "verified".into(),
        checked_at: now_ms(),
        duration_ms: 12,
        request_id: "request-id".into(),
        error_code: None,
    }
}
fn enqueue(
    store: &Store,
    id: &str,
    revision: u64,
    models: &[String],
    automatic: bool,
) -> Result<Option<VerificationBatch>> {
    store.enqueue_verification(id, revision, models, "test", automatic)
}

#[test]
fn migration_from_v1_preserves_records_and_defaults_opt_out() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("v1.db");
    let old = Connection::open(&path)?;
    old.execute_batch(include_str!("../migrations/001_initial.sql"))?;
    old.execute_batch("PRAGMA user_version = 1; INSERT INTO sources VALUES ('old','old','https://example.invalid','none',1,0,0,'[]',NULL,'ready',NULL,1);")?;
    drop(old);
    let store = Store::open(&path)?;
    assert_eq!(store.source("old")?.unwrap().source.status, "ready");
    assert_eq!(store.probe_source("old")?.unwrap().revision, 1);
    assert_eq!(
        store.verification_settings("old")?,
        VerificationSettings::default()
    );
    assert_eq!(
        store
            .connection()?
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
        crate::migrations::SCHEMA_VERSION
    );
    seed(&store, "new", 1)?;
    assert_eq!(
        store.verification_settings("new")?,
        VerificationSettings::default()
    );
    Ok(())
}

#[test]
fn settings_validate_limit_uniqueness_membership_and_demo() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let (revision, models) = seed(&store, "s", 21)?;
    assert!(settings(&store, "s", &models)
        .unwrap_err()
        .to_string()
        .contains("VERIFY_LIMIT"));
    assert!(settings(&store, "s", &[models[0].clone(), models[0].clone()]).is_err());
    assert!(settings(&store, "s", &["unknown".into()]).is_err());
    assert!(enqueue(&store, "s", revision, &models, false).is_err());
    assert!(enqueue(
        &store,
        "s",
        revision,
        &[models[0].clone(), models[0].clone()],
        false
    )
    .is_err());
    assert!(enqueue(&store, "s", revision, &["unknown".into()], false).is_err());
    let mut demo = source("demo", 1);
    demo.is_demo = true;
    let models = demo.models.clone();
    store.save_source(demo, None)?;
    assert!(settings(&store, "demo", &models).is_err());
    assert!(!store.verification_settings("demo")?.enabled);
    assert_eq!(
        store.verification_settings("missing")?,
        VerificationSettings::default()
    );
    Ok(())
}

#[test]
fn revision_tracks_only_probe_configuration_and_null_secret_changes() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    seed(&store, "s", 2)?;
    let mut s = store.source("s")?.unwrap().source;
    s.name = "new name".into();
    s.status = "ready".into();
    s.last_error = Some("code".into());
    s.updated_at += 1;
    store.save_source(s, Some("ciphertext".into()))?;
    store.set_source_status("s", "error", None)?;
    let expected = store.source("s")?.unwrap();
    store.set_source_status_if_current(&expected, "configured", None)?;
    assert_eq!(store.probe_source("s")?.unwrap().revision, 1);
    for field in [
        "base_url",
        "auth_kind",
        "enabled",
        "allow_private",
        "models",
        "secret",
        "null",
    ] {
        let prior = store.probe_source("s")?.unwrap();
        let mut s = prior.record.source;
        let secret = match field {
            "base_url" => {
                s.base_url.push_str("/new");
                prior.record.encrypted_secret
            }
            "auth_kind" => {
                s.auth_kind = AuthKind::None;
                prior.record.encrypted_secret
            }
            "enabled" => {
                s.enabled = false;
                prior.record.encrypted_secret
            }
            "allow_private" => {
                s.allow_private = true;
                prior.record.encrypted_secret
            }
            "models" => {
                s.models.push("new".into());
                prior.record.encrypted_secret
            }
            "secret" => Some("rotated".into()),
            _ => None,
        };
        store.save_source(s, secret)?;
        assert_eq!(
            store.probe_source("s")?.unwrap().revision,
            prior.revision + 1,
            "{field}"
        );
    }
    // The trigger applies to direct SQL writers too, not just Store methods.
    let revision = store.probe_source("s")?.unwrap().revision;
    store
        .connection()?
        .execute("UPDATE sources SET base_url = 'changed' WHERE id = 's'", [])?;
    assert_eq!(store.probe_source("s")?.unwrap().revision, revision + 1);
    Ok(())
}

#[test]
fn sibling_completions_and_source_status_updates_do_not_invalidate_revision() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let (revision, models) = seed(&store, "s", 2)?;
    enqueue(&store, "s", revision, &models, false)?.unwrap();
    let first = store.claim_verification_job()?.unwrap();
    store.set_source_status("s", "relay-status", Some("relay-error"))?;
    assert!(store.complete_verification_job(&first, &check(&first))?);
    let second = store.claim_verification_job()?.unwrap();
    assert!(store.verification_job_current(&second)?);
    assert!(store.complete_verification_job(&second, &check(&second))?);
    let state = store.verification_state("s")?;
    assert_eq!(state.revision, revision);
    assert_eq!(state.checks.len(), 2);
    assert!(state.checks.iter().all(|c| c.status == "verified"));
    let s = store.source("s")?.unwrap().source;
    assert_eq!(s.status, "relay-status");
    assert_eq!(s.last_error.as_deref(), Some("relay-error"));
    assert_eq!(state.batches[0].completed, 2);
    Ok(())
}

#[test]
fn stale_results_rejected_and_previous_checks_report_stale() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let (revision, models) = seed(&store, "s", 2)?;
    enqueue(&store, "s", revision, &models, false)?;
    let first = store.claim_verification_job()?.unwrap();
    store.complete_verification_job(&first, &check(&first))?;
    let late = store.claim_verification_job()?.unwrap();
    let source = store.source("s")?.unwrap().source;
    store.save_source(source, Some("rotation".into()))?;
    assert!(!store.job_current(&late)?);
    assert!(!store.complete_verification_job(&late, &check(&late))?);
    let state = store.verification_state("s")?;
    assert_eq!(state.checks.len(), 1);
    assert_eq!(state.checks[0].status, "stale");
    assert_eq!(state.batches[0].cancelled, 1);
    assert!(enqueue(&store, "s", revision, &models, false)?.is_none());
    Ok(())
}

#[test]
fn automatic_opt_in_selection_and_terminal_dedup_but_manual_rerun() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let (revision, models) = seed(&store, "s", 2)?;
    assert!(enqueue(&store, "s", revision, &models, true)?.is_none());
    settings(&store, "s", &models[..1])?;
    assert!(enqueue(&store, "s", revision, &models, true)?.is_none());
    enqueue(&store, "s", revision, &models[..1], true)?.unwrap();
    assert!(enqueue(&store, "s", revision, &models[..1], false)?.is_none());
    let job = store.claim_verification_job()?.unwrap();
    let mut failed = check(&job);
    failed.status = "auth_error".into();
    store.complete_verification_job(&job, &failed)?;
    assert!(enqueue(&store, "s", revision, &models[..1], true)?.is_none());
    assert!(enqueue(&store, "s", revision, &models[..1], false)?.is_some());
    assert_eq!(store.verification_state("s")?.automatic_attempts_today, 1);
    Ok(())
}

#[test]
fn disabling_or_reselecting_settings_cancels_only_obsolete_automatic_work() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let (revision, models) = seed(&store, "s", 3)?;
    settings(&store, "s", &models[..2])?;
    enqueue(&store, "s", revision, &models[..2], true)?;
    enqueue(&store, "s", revision, &models[2..], false)?;
    let running = store.claim_verification_job()?.unwrap();
    settings(&store, "s", &models[1..2])?;
    assert!(!store.job_current(&running)?);
    assert!(!store.complete_verification_job(&running, &check(&running))?);
    let selected = store.claim_verification_job()?.unwrap();
    assert_eq!(selected.model, models[1]);
    store.set_verification_settings("s", &VerificationSettings::default())?;
    assert!(!store.job_current(&selected)?);
    let manual = store.claim_verification_job()?.unwrap();
    assert!(!manual.automatic);
    assert!(store.complete_verification_job(&manual, &check(&manual))?);
    Ok(())
}

#[test]
fn daily_cap_counts_admissions_after_cancel_and_survives_restart_and_delete() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("db");
    let store = Store::open(&path)?;
    let (revision, models) = seed(&store, "s", 20)?;
    settings(&store, "s", &models)?;
    for _ in 0..2 {
        enqueue(&store, "s", revision, &models, true)?.unwrap();
        assert_eq!(store.cancel_verification("s", None)?, 20);
    }
    drop(store);
    let store = Store::open(&path)?;
    assert_eq!(store.verification_state("s")?.automatic_attempts_today, 40);
    assert_eq!(
        enqueue(&store, "s", revision, &models[..1], true)
            .unwrap_err()
            .to_string(),
        "VERIFY_LIMIT"
    );
    store.delete_source("s")?;
    let (revision, models) = seed(&store, "s", 1)?;
    settings(&store, "s", &models)?;
    assert!(enqueue(&store, "s", revision, &models, true).is_err());
    let (other_revision, other_models) = seed(&store, "other", 1)?;
    settings(&store, "other", &other_models)?;
    assert!(enqueue(&store, "other", other_revision, &other_models, true)?.is_some());
    // Manual work is not charged against automatic budget.
    assert!(enqueue(&store, "s", revision, &models, false)?.is_some());
    Ok(())
}

#[test]
fn global_queue_cap_atomic_no_partial_admission() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    for n in 0..5 {
        let id = format!("s{n}");
        let (r, m) = seed(&store, &id, 20)?;
        enqueue(&store, &id, r, &m, false)?.unwrap();
    }
    let (r, m) = seed(&store, "overflow", 2)?;
    settings(&store, "overflow", &m)?;
    assert_eq!(
        enqueue(&store, "overflow", r, &m, true)
            .unwrap_err()
            .to_string(),
        "VERIFY_QUEUE_FULL"
    );
    assert!(store.batches("overflow")?.is_empty());
    assert_eq!(
        store
            .verification_state("overflow")?
            .automatic_attempts_today,
        0
    );
    store.cancel_verification("s0", None)?;
    assert!(enqueue(&store, "overflow", r, &m, true)?.is_some());
    Ok(())
}

#[test]
fn concurrent_enqueues_deduplicate_across_connections() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("db");
    let store = Store::open(&path)?;
    let (revision, models) = seed(&store, "s", 20)?;
    let barrier = Arc::new(Barrier::new(4));
    let mut handles = Vec::new();
    for _ in 0..4 {
        let store = Store::open(&path)?;
        let models = models.clone();
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || -> Result<_> {
            barrier.wait();
            enqueue(&store, "s", revision, &models, false)
        }));
    }
    let mut winners = 0;
    for handle in handles {
        winners += usize::from(handle.join().unwrap()?.is_some());
    }
    assert_eq!(winners, 1);
    assert_eq!(store.batches("s")?.len(), 1);
    Ok(())
}

#[test]
fn concurrent_claims_global_two_and_one_per_source() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("db");
    let store = Store::open(&path)?;
    for id in ["a", "b", "c"] {
        let (r, m) = seed(&store, id, 3)?;
        enqueue(&store, id, r, &m, false)?;
    }
    let barrier = Arc::new(Barrier::new(5));
    let mut handles = Vec::new();
    for _ in 0..5 {
        let store = Store::open(&path)?;
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || -> Result<_> {
            barrier.wait();
            store.claim_verification_job()
        }));
    }
    let mut jobs = Vec::new();
    for handle in handles {
        if let Some(job) = handle.join().unwrap()? {
            jobs.push(job);
        }
    }
    assert_eq!(jobs.len(), 2);
    assert_ne!(jobs[0].source_id, jobs[1].source_id);
    store.complete_verification_job(&jobs[0], &check(&jobs[0]))?;
    assert!(store.claim_verification_job()?.is_some());
    Ok(())
}

#[test]
fn cancel_batch_preserves_cancelled_result_and_other_batch() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let (r, m) = seed(&store, "s", 2)?;
    let batch = enqueue(&store, "s", r, &m[..1], false)?.unwrap();
    enqueue(&store, "s", r, &m[1..], false)?;
    let job = store.claim_verification_job()?.unwrap();
    assert_eq!(store.cancel_verification("s", Some(&batch.id))?, 1);
    assert_eq!(store.cancel_verification("s", Some(&batch.id))?, 0);
    assert!(!store.complete_verification_job(&job, &check(&job))?);
    assert!(store.verification_state("s")?.checks.is_empty());
    let other = store.claim_verification_job()?.unwrap();
    assert_ne!(other.batch_id, batch.id);
    Ok(())
}

#[test]
fn source_deletion_cascades_and_late_worker_cannot_resurrect() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let (r, m) = seed(&store, "s", 2)?;
    settings(&store, "s", &m)?;
    enqueue(&store, "s", r, &m, true)?;
    let first = store.claim_verification_job()?.unwrap();
    store.complete_verification_job(&first, &check(&first))?;
    let late = store.claim_verification_job()?.unwrap();
    store.delete_source("s")?;
    assert!(!store.job_current(&late)?);
    assert!(!store.complete_verification_job(&late, &check(&late))?);
    assert!(store.probe_source("s")?.is_none());
    for table in [
        "verification_jobs",
        "verification_batches",
        "verification_checks",
        "verification_settings",
    ] {
        assert_eq!(
            store
                .connection()?
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, usize>(0))?,
            0
        );
    }
    assert!(enqueue(&store, "s", r, &m, false)?.is_none());
    Ok(())
}

#[test]
fn restart_interrupts_without_replay_or_overwriting_terminal_results() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("db");
    let store = Store::open(&path)?;
    let (r, m) = seed(&store, "s", 3)?;
    enqueue(&store, "s", r, &m, false)?;
    let done = store.claim_verification_job()?.unwrap();
    store.complete_verification_job(&done, &check(&done))?;
    let running = store.claim_verification_job()?.unwrap();
    drop(store);
    let store = Store::open(&path)?;
    store.interrupt_verification()?;
    store.interrupt_verification()?;
    assert!(store.claim_verification_job()?.is_none());
    assert!(!store.complete_verification_job(&running, &check(&running))?);
    let batch = store.batches("s")?.remove(0);
    assert_eq!(batch.completed, 1);
    assert_eq!(batch.cancelled, 2);
    assert_eq!(
        batch
            .jobs
            .iter()
            .filter(|j| j.status == "interrupted")
            .count(),
        2
    );
    assert_eq!(store.verification_state("s")?.checks.len(), 1);
    Ok(())
}

#[test]
fn batches_latest_ten_and_completion_identity_validation() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let (r, m) = seed(&store, "s", 1)?;
    let mut last = String::new();
    for _ in 0..12 {
        last = enqueue(&store, "s", r, &m, false)?.unwrap().id;
        store.cancel_verification("s", None)?;
    }
    let batches = store.batches("s")?;
    assert_eq!(batches.len(), 10);
    assert_eq!(batches[0].id, last);
    enqueue(&store, "s", r, &m, false)?;
    let job = store.claim_verification_job()?.unwrap();
    let mut invalid = check(&job);
    invalid.model = "wrong".into();
    assert!(store.complete_verification_job(&job, &invalid).is_err());
    assert!(store.job_current(&job)?);
    assert!(store.complete_verification_job(&job, &check(&job))?);
    assert!(!store.complete_verification_job(&job, &check(&job))?);
    Ok(())
}

#[test]
fn auth_or_quota_completion_atomically_cancels_only_same_batch_siblings() -> Result<()> {
    for code in [
        "upstream_authentication_failed",
        "upstream_quota_exceeded",
        "source_secret_missing",
        "source_secret_invalid",
    ] {
        let dir = tempdir()?;
        let path = dir.path().join("db");
        let store = Store::open(&path)?;
        let observer = Store::open(&path)?;
        let (r, m) = seed(&store, "s", 3)?;
        let paused = enqueue(&store, "s", r, &m[..2], false)?.unwrap();
        let other = enqueue(&store, "s", r, &m[2..], false)?.unwrap();
        let job = store.claim_verification_job()?.unwrap();
        let mut failure = check(&job);
        failure.status = "unavailable".into();
        failure.error_code = Some(code.into());
        assert!(store.complete_verification_job(&job, &failure)?);
        let batch = observer
            .batches("s")?
            .into_iter()
            .find(|b| b.id == paused.id)
            .unwrap();
        assert_eq!(batch.completed, 1);
        assert_eq!(batch.cancelled, 1);
        assert_eq!(batch.queued, 0);
        let next = observer.claim_verification_job()?.unwrap();
        assert_eq!(next.batch_id, other.id);
    }
    Ok(())
}

#[test]
fn omitted_settings_save_preserves_concurrent_opt_out_and_cancellation() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("db");
    let store = Store::open(&path)?;
    let editor = Store::open(&path)?;
    let (revision, models) = seed(&store, "s", 2)?;
    settings(&store, "s", &models)?;
    enqueue(&store, "s", revision, &models, true)?;
    let job = store.claim_verification_job()?.unwrap();
    let snapshot = store.source("s")?.unwrap();
    std::thread::spawn(move || {
        editor.set_verification_settings("s", &VerificationSettings::default())
    })
    .join()
    .unwrap()?;
    let mut edited = snapshot.source.clone();
    edited.name = "omitted settings write".into();
    assert!(store
        .save_source_with_verification_if_current(
            &snapshot,
            edited,
            snapshot.encrypted_secret.clone(),
            None
        )?
        .is_some());
    assert_eq!(
        store.verification_settings("s")?,
        VerificationSettings::default()
    );
    assert!(!store.job_current(&job)?);
    assert!(enqueue(&store, "s", revision, &models, true)?.is_none());
    Ok(())
}

#[test]
fn combined_source_settings_invalid_input_and_sql_failure_roll_back_both() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let invalid = VerificationSettings {
        enabled: true,
        models: vec!["unknown".into()],
    };
    assert!(store
        .save_source_with_verification(source("new", 1), None, Some(&invalid))
        .is_err());
    assert!(store.source("new")?.is_none());
    let s = source("s", 2);
    let opt_in = VerificationSettings {
        enabled: true,
        models: s.models.clone(),
    };
    store.save_source_with_verification(s, Some("ciphertext".into()), Some(&opt_in))?;
    let expected = store.source("s")?.unwrap();
    let revision = store.probe_source("s")?.unwrap().revision;
    let mut edited = expected.source.clone();
    edited.base_url.push_str("/changed");
    assert!(store
        .save_source_with_verification_if_current(&expected, edited.clone(), None, Some(&invalid))
        .is_err());
    assert_eq!(store.probe_source("s")?.unwrap().revision, revision);
    assert_eq!(store.verification_settings("s")?, opt_in);
    store.connection()?.execute_batch("CREATE TRIGGER reject_verification_settings BEFORE UPDATE ON verification_settings BEGIN SELECT RAISE(ABORT, 'private'); END;")?;
    assert!(store
        .save_source_with_verification_if_current(
            &expected,
            edited,
            None,
            Some(&VerificationSettings::default())
        )
        .is_err());
    assert_eq!(store.probe_source("s")?.unwrap().revision, revision);
    assert_eq!(
        store.source("s")?.unwrap().encrypted_secret,
        expected.encrypted_secret
    );
    assert_eq!(store.verification_settings("s")?, opt_in);
    Ok(())
}

#[test]
fn model_sync_intersects_latest_settings_without_restoring_stale_selection() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("db");
    let store = Store::open(&path)?;
    let editor = Store::open(&path)?;
    let (_, models) = seed(&store, "s", 3)?;
    settings(&store, "s", &models)?;
    let discovery_snapshot = store.source("s")?.unwrap();
    editor.set_verification_settings(
        "s",
        &VerificationSettings {
            enabled: false,
            models: models[1..2].to_vec(),
        },
    )?;
    let updated = store
        .update_models_with_verification_if_current(&discovery_snapshot, models[..2].to_vec())?
        .unwrap();
    assert_eq!(updated.models, models[..2]);
    assert_eq!(
        store.verification_settings("s")?,
        VerificationSettings {
            enabled: false,
            models: models[1..2].to_vec()
        }
    );
    settings(&store, "s", &models[1..2])?;
    let snapshot = store.source("s")?.unwrap();
    store
        .update_models_with_verification_if_current(&snapshot, models[..1].to_vec())?
        .unwrap();
    assert_eq!(
        store.verification_settings("s")?,
        VerificationSettings::default()
    );
    assert!(store
        .update_models_with_verification_if_current(&snapshot, models)?
        .is_none());
    Ok(())
}

#[test]
fn obsolete_queued_jobs_are_cancelled_before_claim_and_disabled_sources_no_work() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(&dir.path().join("db"))?;
    let (r, m) = seed(&store, "s", 1)?;
    settings(&store, "s", &m)?;
    enqueue(&store, "s", r, &m, true)?;
    // Demo flag is not a config-revision field; claim must independently revalidate it.
    let mut s = store.source("s")?.unwrap().source;
    s.is_demo = true;
    store.save_source(s, Some("ciphertext".into()))?;
    assert!(store.claim_verification_job()?.is_none());
    assert_eq!(store.batches("s")?[0].cancelled, 1);
    let mut s = store.source("s")?.unwrap().source;
    s.enabled = false;
    store.save_source(s, Some("ciphertext".into()))?;
    let r = store.probe_source("s")?.unwrap().revision;
    assert!(enqueue(&store, "s", r, &m, false)?.is_none());
    Ok(())
}

/// A job whose worker died (or whose completion write never landed) must not
/// occupy a worker slot forever: two such rows would stop verification
/// entirely. An expired lease is reclaimed as a **failed** job — never
/// requeued, because repairing the queue must not re-query an upstream.
#[test]
fn expired_lease_reclaims_running_jobs_without_reprobing() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("db");
    let store = Store::open(&path)?;
    for id in ["a", "b"] {
        let (revision, models) = seed(&store, id, 1)?;
        enqueue(&store, id, revision, &models, false)?;
        assert!(store.claim_verification_job()?.is_some());
    }
    // Both slots are occupied, so a third source is not claimable yet.
    let (revision, models) = seed(&store, "c", 1)?;
    enqueue(&store, "c", revision, &models, false)?;
    assert!(store.claim_verification_job()?.is_none());

    // Simulate two dead workers: their leases are far in the past.
    store.connection()?.execute(
        "UPDATE verification_jobs SET running_at = 0 WHERE status = 'running'",
        [],
    )?;

    // The stuck jobs are retired as failures, freeing both slots.
    assert!(
        store.claim_verification_job()?.is_some(),
        "capacity must be released after lease expiry"
    );
    let rows: Vec<(String, String)> = store
        .connection()?
        .prepare("SELECT status, COALESCE(error_code,'') FROM verification_jobs WHERE source_id IN ('a','b')")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    assert!(
        rows.iter()
            .all(|(status, code)| status == "failed" && code == "verification_lease_expired"),
        "reclaimed jobs must be failed, not requeued: {rows:?}"
    );
    Ok(())
}
