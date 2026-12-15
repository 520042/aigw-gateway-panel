-- Additive: a configured Provider connection, the unit that owns one
-- implementation, one site, one optional account reference and an explicitly
-- approved capability set. Old `sources` rows are not copied: a connection is
-- created only by an operator action (G1/G2), and credentials remain in the
-- Vault (`credential_ref` is an opaque id, never bytes).
CREATE TABLE provider_connections (
    id TEXT PRIMARY KEY,
    provider_id TEXT NOT NULL,
    display_name TEXT NOT NULL,
    site TEXT,
    implementation_kind TEXT NOT NULL CHECK (implementation_kind IN ('first_party', 'package')),
    implementation_id TEXT,
    package_name TEXT,
    package_version TEXT,
    package_sha256 TEXT,
    execution_fingerprint TEXT,
    base_url TEXT,
    auth_kind TEXT NOT NULL CHECK (auth_kind IN ('none', 'api_key', 'oauth', 'device', 'cookie', 'static_token')),
    credential_ref TEXT,
    capabilities TEXT NOT NULL DEFAULT '[]',
    enabled INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'unconfigured',
    last_error TEXT,
    revision INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX provider_connections_by_provider ON provider_connections(provider_id, site);