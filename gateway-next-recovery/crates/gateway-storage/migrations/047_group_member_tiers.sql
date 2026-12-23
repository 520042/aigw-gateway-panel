-- A group's member may be sent in its vendor's fast mode (magpie's
-- `Group.Fast` / `Group.Ultra`): `standard` (the default, nothing sent),
-- `fast` (service_tier `priority` on the wire) or `ultrafast` (service_tier
-- `ultrafast`, sent where the vendor has it and falling back to `priority`
-- where it does not). Empty = unset, which behaves exactly as before.
--
-- One table, keyed like `route_group_disabled_members`, so a member not in
-- the group's member list is simply ignored. The string is a tier word, not a
-- boolean, so `fast` and `ultrafast` share one place without a second table.
CREATE TABLE IF NOT EXISTS route_group_member_tiers (
    group_name TEXT NOT NULL,
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    tier TEXT NOT NULL,
    PRIMARY KEY (group_name, source_id, model)
);

CREATE TRIGGER IF NOT EXISTS route_group_member_tiers_cleanup
AFTER DELETE ON route_groups
BEGIN
    DELETE FROM route_group_member_tiers WHERE group_name = OLD.name;
END;
