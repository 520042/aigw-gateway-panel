-- Remember which plugin execution semantics a source was last validated under.
--
-- The identity is a host-computed fingerprint of the adapter's executable
-- semantics (paths, credential placement, capabilities, effective field
-- bindings). It is keyed by plugin id because that is what a source binds to;
-- keeping one row per registered plugin also means a source created between two
-- restarts starts from a known identity instead of being re-invalidated.
--
-- Display text, translations and manifest formatting are excluded from the
-- fingerprint, so cosmetic edits never disturb verified models.
CREATE TABLE plugin_execution_identities (
    plugin_id TEXT PRIMARY KEY CHECK (length(plugin_id) BETWEEN 1 AND 64),
    identity TEXT NOT NULL CHECK (length(identity) BETWEEN 1 AND 128),
    updated_at INTEGER NOT NULL
);

-- Existing databases have no recorded identity. Leaving the table empty makes
-- the first reconciliation invalidate conservatively, which is the safe default.
