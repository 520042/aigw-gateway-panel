CREATE TABLE sources (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    base_url TEXT NOT NULL,
    auth_kind TEXT NOT NULL CHECK (auth_kind IN ('none', 'bearer')),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    allow_private INTEGER NOT NULL CHECK (allow_private IN (0, 1)),
    is_demo INTEGER NOT NULL CHECK (is_demo IN (0, 1)),
    models TEXT NOT NULL,
    encrypted_secret TEXT,
    status TEXT NOT NULL,
    last_error TEXT,
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
);

CREATE TABLE access_keys (
    id TEXT PRIMARY KEY NOT NULL,
    label TEXT NOT NULL,
    prefix TEXT NOT NULL,
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    token_hash BLOB NOT NULL UNIQUE CHECK (length(token_hash) = 32)
);

-- Metadata only: no chat messages, request/response bodies, or credentials.
-- Intentionally no source foreign key: deleting a source retains its history.
CREATE TABLE requests (
    id TEXT PRIMARY KEY NOT NULL,
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    status TEXT NOT NULL,
    status_code INTEGER NOT NULL CHECK (status_code BETWEEN 0 AND 65535),
    error_code TEXT,
    stream INTEGER NOT NULL CHECK (stream IN (0, 1)),
    ttfb_ms INTEGER CHECK (ttfb_ms >= 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    input_tokens INTEGER CHECK (input_tokens >= 0),
    output_tokens INTEGER CHECK (output_tokens >= 0),
    total_tokens INTEGER CHECK (total_tokens >= 0),
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
);
CREATE INDEX requests_latest ON requests (created_at DESC);
CREATE INDEX sources_latest ON sources (updated_at DESC, id);
CREATE INDEX access_keys_latest ON access_keys (created_at DESC, id);
