-- Per-attempt ledger for one client request.
--
-- `requests` records the final outcome; this table records what actually
-- happened on the way there: which account/source was tried, whether it failed,
-- why, and how long it took. A retry is an attempt, not a second client request.
--
-- No foreign key to `requests`: attempts are written while the request is still
-- in flight, and the final row is written when it settles. Both share the
-- request id, which is the join key and is already unique.
CREATE TABLE request_attempts (
    request_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    source_id TEXT NOT NULL,
    -- Opaque Vault account id, never an email or a token.
    account_id TEXT,
    model TEXT NOT NULL,
    status TEXT NOT NULL,
    status_code INTEGER NOT NULL CHECK (status_code >= 0),
    error_code TEXT,
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    PRIMARY KEY (request_id, position)
);

CREATE INDEX request_attempts_by_request ON request_attempts (request_id, position);
