-- A package connection follows the package's active version by default. An
-- explicit pin stops it: enabling another version will not rebind it, so the
-- operator can hold one connection on the version it is on today (including
-- the current active one) while others follow.
--
-- Kept as its own table so the pin is additive: rows without an entry follow,
-- and the connection row itself (and its serialized shape) is untouched.
CREATE TABLE IF NOT EXISTS provider_connection_package_pins (
    connection_id TEXT PRIMARY KEY,
    pinned_at INTEGER NOT NULL
);
