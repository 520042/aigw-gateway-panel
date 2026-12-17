-- Group members may be written as a pattern instead of one exact model.
--
-- A pattern is `<provider>/<model glob>` (glob: `*` any run, `?` one character),
-- optionally prefixed with `free:` to keep only models the catalogue marks free.
-- Patterns live beside the explicit members: explicit ones stay editable, and a
-- pattern picks up models published later without the operator editing the group
-- again. Expansion happens when a request is planned, so a model that disappears
-- simply stops matching.
CREATE TABLE IF NOT EXISTS route_group_patterns (
    group_name TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    pattern TEXT NOT NULL,
    weight INTEGER NOT NULL DEFAULT 1 CHECK (weight >= 1 AND weight <= 1000),
    PRIMARY KEY (group_name, position)
);

CREATE TRIGGER IF NOT EXISTS route_group_patterns_cleanup
AFTER DELETE ON route_groups
BEGIN
    DELETE FROM route_group_patterns WHERE group_name = OLD.name;
END;
