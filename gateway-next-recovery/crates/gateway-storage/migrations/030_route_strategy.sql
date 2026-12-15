-- Additive: a group picks how its members are ordered, and each member may
-- carry a weight. Nothing existing changes meaning: every group starts on
-- `order`, which is exactly the behaviour before this migration, and every
-- member starts at weight 1.
--
-- The strategy is stored on the group rather than in a separate table because
-- it is one value per group and must be read with the member list in the same
-- query path; a second table would let the two disagree.
ALTER TABLE route_groups ADD COLUMN strategy TEXT NOT NULL DEFAULT 'order';

-- Weights are only read by the `weighted` strategy. The range is 1..=1000,
-- validated on write (magpie's range, so a value copied from it means the same
-- thing here). 0 is not "excluded": a member the operator does not want is
-- removed from the group, which is visible. An implicit exclusion by weight
-- would make a listed member silently unreachable.
ALTER TABLE route_group_members ADD COLUMN weight INTEGER NOT NULL DEFAULT 1;

-- The last allowance reading per connection, as the package's own `auth.usage`
-- hook reported it.
--
-- One row per connection, replaced on every refresh: this is a cache, not a
-- history. A history would need a retention policy and a windowing rule that
-- nobody asked for, and every reader here wants "what does it say now".
--
-- `windows` keeps the package's JSON verbatim so a new window field reaches the
-- console without a migration. `provenance` says where the reading came from:
-- `package` (the connection's own package), `borrowed:<package id>` (a package
-- of the same provider read on this connection's behalf), or `none` (no
-- readable allowance — the connection is *unknown*, not empty).
CREATE TABLE connection_allowances (
    connection_id TEXT PRIMARY KEY NOT NULL,
    read_at INTEGER NOT NULL CHECK (read_at >= 0),
    provenance TEXT NOT NULL,
    plan TEXT,
    windows TEXT NOT NULL,
    error TEXT
);

-- Cooldown after a failed attempt, keyed by (connection, model).
--
-- Per model, not per connection: a 429 for one model says nothing about the
-- same account's other models, and cooling the whole connection would turn one
-- model's rate limit into an outage. This mirrors the existing account pool,
-- which cools per (source, account) for the same reason.
--
-- Rows are advisory, never a hard stop: when every member of a group is
-- cooling, the one that recovers soonest is used anyway. Refusing the request
-- would convert a temporary rate limit into a permanent failure.
CREATE TABLE connection_cooldowns (
    connection_id TEXT NOT NULL,
    model TEXT NOT NULL,
    until_ms INTEGER NOT NULL CHECK (until_ms >= 0),
    reason TEXT NOT NULL,
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
    PRIMARY KEY (connection_id, model)
);
