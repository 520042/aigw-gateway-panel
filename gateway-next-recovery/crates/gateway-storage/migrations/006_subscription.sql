-- Subscription accounts: identities whose credentials renew (OAuth2) or carry
-- a known expiry (static token). Secrets live only in the encrypted vault, so
-- this table holds metadata plus an opaque pointer, never credential bytes.
CREATE TABLE subscription_accounts (
    id TEXT PRIMARY KEY,
    platform TEXT NOT NULL,
    name TEXT NOT NULL,
    status TEXT NOT NULL,
    expires_at INTEGER,
    last_refresh_at INTEGER,
    last_refresh_error TEXT,
    encrypted_credential TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

-- Which sources draw their credential from which account. A separate table
-- keeps the sources schema and its positional column contract untouched.
-- The revision-invalidation triggers live in 008: databases that already ran
-- this migration must gain them without rewriting executed history.
CREATE TABLE source_subscription (
    source_id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL
);
