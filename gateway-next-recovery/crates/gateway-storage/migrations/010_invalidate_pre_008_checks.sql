-- One-off invalidation for databases that upgraded across the period when
-- switching a subscription account did NOT bump config_revision.
--
-- Migration 008 adds the trigger for *future* switches, but checks recorded
-- while an earlier build was in use can still claim to be current for a
-- source whose credential source has since changed silently. Every existing
-- check is retired once, so nothing stale is presented as fresh after the
-- upgrade. Nothing is probed or re-queued here: the operator re-verifies.
UPDATE verification_checks SET status = 'stale';

-- Also retire queued/running jobs so a worker cannot publish a result that was
-- produced against the pre-upgrade assumption.
UPDATE verification_jobs
   SET status = 'cancelled', error_code = 'upgrade_invalidated'
 WHERE status IN ('queued', 'running');
