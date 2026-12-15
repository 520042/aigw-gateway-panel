-- Additive: per-source model metadata. `sources.models` remains the compatibility
-- list; this table is the richer view and survives a model disappearing from an
-- upstream catalogue as `deprecated` instead of silently dropping the binding.
CREATE TABLE source_models (
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    display_name TEXT,
    owned_by TEXT,
    reasoning INTEGER NOT NULL DEFAULT 0,
    context_window INTEGER,
    max_output_tokens INTEGER,
    modalities TEXT NOT NULL DEFAULT '["text"]',
    kind TEXT NOT NULL DEFAULT 'chat',
    free INTEGER NOT NULL DEFAULT 0,
    origin TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'available',
    fetched_at INTEGER,
    first_seen_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    deprecated_at INTEGER,
    PRIMARY KEY (source_id, model),
    FOREIGN KEY (source_id) REFERENCES sources(id) ON DELETE CASCADE
);

CREATE INDEX source_models_by_status ON source_models(source_id, status);

-- Backfill from the compatibility list. This is not a guess: every row is the
-- model id that already exists, with unknown metadata left null and origin
-- `manual`. A later sync replaces the metadata and origin.
INSERT OR IGNORE INTO source_models
    (source_id, model, display_name, owned_by, reasoning, context_window,
     max_output_tokens, modalities, kind, free, origin, status, fetched_at,
     first_seen_at, last_seen_at, deprecated_at)
SELECT s.id, j.value, j.value, NULL, 0, NULL, NULL, '["text"]', 'chat',
       CASE WHEN instr(lower(j.value), 'free') > 0 THEN 1 ELSE 0 END,
       'manual', 'available', NULL, s.updated_at, s.updated_at, NULL
FROM sources s, json_each(s.models) j
WHERE j.type = 'text';
