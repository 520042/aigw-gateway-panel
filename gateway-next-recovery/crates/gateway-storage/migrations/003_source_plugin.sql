-- Bind each source to the adapter plugin that handles it. Existing rows keep
-- the built-in identifier, so the migration needs no data rewrite and no
-- existing source changes meaning.
ALTER TABLE sources ADD COLUMN plugin_id TEXT NOT NULL DEFAULT 'openai-compatible'
    CHECK (length(plugin_id) BETWEEN 1 AND 64);

-- Replacing the adapter is a configuration change like any other: results from
-- the previous adapter must not stay labelled fresh. SQLite cannot alter a
-- trigger in place, so it is recreated with plugin_id in the change set.
DROP TRIGGER verification_source_revision;
CREATE TRIGGER verification_source_revision AFTER UPDATE OF
    base_url, auth_kind, enabled, allow_private, models, encrypted_secret, plugin_id ON sources
WHEN OLD.base_url IS NOT NEW.base_url OR OLD.auth_kind IS NOT NEW.auth_kind
    OR OLD.enabled IS NOT NEW.enabled OR OLD.allow_private IS NOT NEW.allow_private
    OR OLD.models IS NOT NEW.models OR OLD.encrypted_secret IS NOT NEW.encrypted_secret
    OR OLD.plugin_id IS NOT NEW.plugin_id
BEGIN
    UPDATE sources SET config_revision = OLD.config_revision + 1 WHERE id = NEW.id;
    UPDATE verification_jobs SET status = 'cancelled'
        WHERE source_id = NEW.id AND status IN ('queued', 'running');
END;
