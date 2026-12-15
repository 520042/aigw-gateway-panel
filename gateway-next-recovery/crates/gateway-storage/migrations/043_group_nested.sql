-- A group may hold another group as a member.
--
-- The reference project lets a routing group contain `group/<id>` members, up to
-- eight levels deep. Nested groups are stored apart from the concrete
-- (connection, model) members so a group's own list stays readable, and so
-- removing the inner group never silently rewrites the outer group's explicit
-- members. Expansion happens when a request is planned; a cycle is refused at
-- save time, never resolved by dropping members.
CREATE TABLE IF NOT EXISTS route_group_nested (
    group_name TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    nested TEXT NOT NULL,
    weight INTEGER NOT NULL DEFAULT 1 CHECK (weight >= 1 AND weight <= 1000),
    PRIMARY KEY (group_name, position)
);

CREATE INDEX IF NOT EXISTS route_group_nested_by_group
    ON route_group_nested (nested);

CREATE TRIGGER IF NOT EXISTS route_group_nested_cleanup
AFTER DELETE ON route_groups
BEGIN
    DELETE FROM route_group_nested WHERE group_name = OLD.name;
END;
