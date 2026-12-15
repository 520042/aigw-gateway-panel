-- Explicit exclusions for an automatically collected route group.
--
-- The `free` group is appended by `sync_free_group` after a source is created,
-- synced or edited. Before this table, removing a member by hand lasted only
-- until the next sync: the collector saw the model as eligible again and put it
-- back. Recording the removal is what makes "I removed this on purpose" durable.
--
-- Only the `free` group uses this today. Re-adding the same member through the
-- group editor clears its row, so an explicit restore is possible without a
-- second control.
CREATE TABLE route_group_exclusions (
    group_name TEXT NOT NULL,
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    PRIMARY KEY (group_name, source_id, model)
);
