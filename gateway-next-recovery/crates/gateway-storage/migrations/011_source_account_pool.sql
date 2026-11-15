-- Account pool: one source may draw from several accounts of the same platform.
--
-- Migration 006 created `source_subscription` with `source_id` as the PRIMARY
-- KEY, which allows exactly one account per source. That is the right shape for
-- "my subscription backs this endpoint", but not for "I own three accounts of
-- this platform and want them rotated". Rewriting 006 is forbidden (executed
-- migrations are immutable), so the table is rebuilt here and the existing rows
-- are carried over.
--
-- Ordering matters: `position` decides which account is tried first, so the
-- accounts of one source have a stable, operator-visible order instead of
-- whatever order SQLite happens to return. The existing single account per
-- source becomes position 0.
CREATE TABLE source_account (
    source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    account_id TEXT NOT NULL REFERENCES subscription_accounts(id) ON DELETE CASCADE,
    -- 0-based attempt order within one source. Unique per source so two accounts
    -- cannot claim the same slot.
    position INTEGER NOT NULL DEFAULT 0 CHECK (position >= 0),
    -- Set when an account is temporarily unusable for this source (rate limit,
    -- quota, auth failure). NULL means "eligible". Kept per (source, account)
    -- because a 429 for one model does not make the account useless elsewhere.
    cooldown_until INTEGER,
    -- Why the account is cooling down. A stable code, never upstream text.
    cooldown_reason TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (source_id, account_id),
    UNIQUE (source_id, position)
);

CREATE INDEX source_account_by_account ON source_account (account_id);

INSERT INTO source_account (source_id, account_id, position, created_at)
SELECT source_id, account_id,
       -- Number the existing rows per source in case a database somehow holds
       -- more than one (a hand-edited file could); 006's primary key makes that
       -- impossible in practice, but the migration must not fail if it happens.
       ROW_NUMBER() OVER (PARTITION BY source_id ORDER BY account_id) - 1,
       CAST(strftime('%s', 'now') AS INTEGER) * 1000
FROM source_subscription;

-- The old table's triggers (migration 008) name it directly, so they are
-- recreated against the new one. Same semantics: changing which accounts back a
-- source is a credential change, so old verification results must not stay
-- fresh and running jobs are cancelled.
DROP TRIGGER IF EXISTS source_subscription_revision_insert;
DROP TRIGGER IF EXISTS source_subscription_revision_delete;

DROP TABLE source_subscription;

CREATE TRIGGER IF NOT EXISTS source_account_revision_insert
AFTER INSERT ON source_account
BEGIN
    UPDATE sources SET config_revision = config_revision + 1 WHERE id = NEW.source_id;
    UPDATE verification_jobs SET status = 'cancelled'
        WHERE source_id = NEW.source_id AND status IN ('queued', 'running');
END;

CREATE TRIGGER IF NOT EXISTS source_account_revision_delete
AFTER DELETE ON source_account
BEGIN
    UPDATE sources SET config_revision = config_revision + 1 WHERE id = OLD.source_id;
    UPDATE verification_jobs SET status = 'cancelled'
        WHERE source_id = OLD.source_id AND status IN ('queued', 'running');
END;

-- A cooldown expiring is *not* a configuration change: it must not invalidate
-- verification results, so no trigger covers UPDATE.
