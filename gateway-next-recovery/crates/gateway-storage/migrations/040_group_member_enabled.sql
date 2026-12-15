-- A member may stay in a group while switched off. Dropping it would lose its
-- place and weight; keeping a disabled pair here lets the planner skip it and
-- the console show it as paused. The group's member list stays the source of
-- order and weight.
CREATE TABLE IF NOT EXISTS route_group_disabled_members (
    group_name TEXT NOT NULL,
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    PRIMARY KEY (group_name, source_id, model)
);

CREATE TRIGGER IF NOT EXISTS route_group_disabled_cleanup
AFTER DELETE ON route_groups
BEGIN
    DELETE FROM route_group_disabled_members WHERE group_name = OLD.name;
END;
