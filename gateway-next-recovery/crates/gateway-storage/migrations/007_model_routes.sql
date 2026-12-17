-- Explicit model routes: a stable alias the agent calls, mapped to exactly one
-- (source, upstream model) pair. Ambiguous same-name models across sources are
-- never auto-picked; an explicit route is the only way to disambiguate.
CREATE TABLE model_routes (
    alias TEXT PRIMARY KEY,
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    last_used_at INTEGER
);
