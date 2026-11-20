-- Route groups: a name the client calls, mapping to an ordered list of real
-- (source, model) targets.
--
-- This is a different thing from `model_routes`. An alias is a stable name pinned
-- to one destination, and its chain only advances when an earlier target becomes
-- *unavailable*. A group is a bucket the operator fills with candidates and lets
-- the gateway pick from, which is what "auto" and "free" mean: "whichever of
-- these can serve right now".
--
-- Resolution order matters and is deliberate: a real model name wins, then an
-- alias, then a group. Groups therefore cannot shadow an existing model, and the
-- save path rejects a name that collides with an alias or a model it can see.
CREATE TABLE route_groups (
    name TEXT PRIMARY KEY NOT NULL,
    description TEXT,
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
);

-- Members are ordered: position 0 is tried first. The gap-free sequence is the
-- caller's responsibility (`save_route_group` rewrites the whole list), because a
-- partial update would leave holes that make "third member" meaningless.
CREATE TABLE route_group_members (
    group_name TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    PRIMARY KEY (group_name, position)
);

CREATE INDEX route_group_members_by_source ON route_group_members (source_id);

-- Deleting a group must take its members with it; leaving them would make a later
-- group of the same name inherit a stranger's target list.
CREATE TRIGGER IF NOT EXISTS route_group_members_cleanup
AFTER DELETE ON route_groups
BEGIN
    DELETE FROM route_group_members WHERE group_name = OLD.name;
END;

-- The two groups the operator asked for, created empty on purpose. An empty group
-- answers `GROUP_EMPTY` rather than pretending to route, so a fresh install says
-- "this exists, add members" instead of failing somewhere downstream.
INSERT INTO route_groups (name, description, created_at) VALUES
    ('auto', 'Whichever configured target can serve; tried in order.', 0),
    ('free', 'Credential-free lanes; tried in order.', 0);
