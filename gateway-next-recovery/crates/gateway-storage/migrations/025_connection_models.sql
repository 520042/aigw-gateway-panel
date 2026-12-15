-- Additive: the connection-owned catalogue and its encrypted direct secret.
-- A connection does not read `sources` or `source_models`; its models are its
-- own rows and disappear with it. `encrypted_secret` is only for a direct
-- credential (API key) and is encrypted with the connection id as context;
-- account-bound connections keep the secret in the existing Vault account.
ALTER TABLE provider_connections ADD COLUMN encrypted_secret TEXT;
-- Explicit opt-in for a loopback/private base URL. Never inferred from the host.
ALTER TABLE provider_connections ADD COLUMN allow_private INTEGER NOT NULL DEFAULT 0;

CREATE TABLE provider_connection_models (
    connection_id TEXT NOT NULL,
    model TEXT NOT NULL,
    display_name TEXT,
    owned_by TEXT,
    context_window INTEGER,
    max_output_tokens INTEGER,
    modalities TEXT NOT NULL DEFAULT '[]',
    reasoning INTEGER NOT NULL DEFAULT 0,
    free INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'available',
    fetched_at INTEGER,
    first_seen_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    PRIMARY KEY (connection_id, model),
    FOREIGN KEY (connection_id) REFERENCES provider_connections(id) ON DELETE CASCADE
);

CREATE INDEX provider_connection_models_by_connection ON provider_connection_models(connection_id);