-- Additive: the two system group names exist in a fresh or fully refactored
-- database. This seeds only empty rows; it never restores members, aliases or
-- source references from the retired catalogue.
INSERT INTO route_groups (name, description, created_at)
SELECT 'auto', 'Whichever configured target can serve; tried in order.', 0
WHERE NOT EXISTS (SELECT 1 FROM route_groups WHERE name = 'auto');

INSERT INTO route_groups (name, description, created_at)
SELECT 'free', 'Credential-free lanes; tried in order.', 0
WHERE NOT EXISTS (SELECT 1 FROM route_groups WHERE name = 'free');