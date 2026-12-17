ALTER TABLE sources ADD COLUMN config_revision INTEGER NOT NULL DEFAULT 1 CHECK (config_revision > 0);

CREATE TABLE verification_settings (
    source_id TEXT PRIMARY KEY NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    enabled INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    models TEXT NOT NULL DEFAULT '[]'
);
INSERT INTO verification_settings(source_id) SELECT id FROM sources;
CREATE TRIGGER verification_source_insert AFTER INSERT ON sources BEGIN
    INSERT INTO verification_settings(source_id) VALUES (NEW.id);
END;

CREATE TABLE verification_batches (
    id TEXT PRIMARY KEY NOT NULL,
    source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    trigger TEXT NOT NULL,
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
);
CREATE INDEX verification_batches_latest ON verification_batches(source_id, created_at DESC);
CREATE TABLE verification_jobs (
    id TEXT PRIMARY KEY NOT NULL,
    batch_id TEXT NOT NULL REFERENCES verification_batches(id) ON DELETE CASCADE,
    source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    model TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    automatic INTEGER NOT NULL CHECK (automatic IN (0, 1)),
    status TEXT NOT NULL,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    request_id TEXT,
    error_code TEXT
);
CREATE INDEX verification_jobs_queue ON verification_jobs(status, created_at);
CREATE UNIQUE INDEX verification_jobs_active_model ON verification_jobs(source_id, revision, model)
    WHERE status IN ('queued', 'running');
CREATE UNIQUE INDEX verification_jobs_running_source ON verification_jobs(source_id) WHERE status = 'running';
CREATE TABLE verification_checks (
    source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    model TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision > 0),
    status TEXT NOT NULL,
    checked_at INTEGER NOT NULL CHECK (checked_at >= 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    request_id TEXT NOT NULL,
    error_code TEXT,
    PRIMARY KEY(source_id, model)
);
-- Conservative per-source admission accounting survives deletion/recreation of the same ID.
CREATE TABLE verification_daily_admissions (
    source_id TEXT NOT NULL,
    day INTEGER NOT NULL,
    attempts INTEGER NOT NULL CHECK (attempts BETWEEN 0 AND 40),
    PRIMARY KEY(source_id, day)
);
CREATE TRIGGER verification_source_revision AFTER UPDATE OF
    base_url, auth_kind, enabled, allow_private, models, encrypted_secret ON sources
WHEN OLD.base_url IS NOT NEW.base_url OR OLD.auth_kind IS NOT NEW.auth_kind
    OR OLD.enabled IS NOT NEW.enabled OR OLD.allow_private IS NOT NEW.allow_private
    OR OLD.models IS NOT NEW.models OR OLD.encrypted_secret IS NOT NEW.encrypted_secret
BEGIN
    UPDATE sources SET config_revision = OLD.config_revision + 1 WHERE id = NEW.id;
    UPDATE verification_jobs SET status = 'cancelled'
        WHERE source_id = NEW.id AND status IN ('queued', 'running');
END;
