-- Per-source request adjustments.
--
-- Some upstreams reject a field the gateway sends for everyone else (`tools` is
-- the common one). The fix has to be per source, and it has to be visible in the
-- console, so the rules live in their own table rather than as an opaque blob on
-- the source row: an operator can see and edit them individually.
--
-- Kept as JSON because a rule is a small structure that is always read and
-- written as a whole; a column per rule attribute would add joins without
-- enabling any query the console needs.
CREATE TABLE source_adjustments (
    source_id TEXT PRIMARY KEY NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    -- JSON array of rules. Validated on write; an unreadable value is treated as
    -- "no rules" rather than failing the request, because a corrupt adjustment
    -- must never take a working source offline.
    rules TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
