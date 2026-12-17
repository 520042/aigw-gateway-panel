-- Switching (or removing) the backing subscription account is a credential
-- change exactly like replacing the stored secret: old verification results
-- must not stay labelled fresh, and running jobs are cancelled with the
-- revision bump. This lives in its own migration because databases that
-- already applied 006 must gain the triggers without rewriting executed
-- migration history.
CREATE TRIGGER IF NOT EXISTS source_subscription_revision_insert AFTER INSERT ON source_subscription
BEGIN
    UPDATE sources SET config_revision = config_revision + 1 WHERE id = NEW.source_id;
    UPDATE verification_jobs SET status = 'cancelled'
        WHERE source_id = NEW.source_id AND status IN ('queued', 'running');
END;
CREATE TRIGGER IF NOT EXISTS source_subscription_revision_delete AFTER DELETE ON source_subscription
BEGIN
    UPDATE sources SET config_revision = config_revision + 1 WHERE id = OLD.source_id;
    UPDATE verification_jobs SET status = 'cancelled'
        WHERE source_id = OLD.source_id AND status IN ('queued', 'running');
END;
