-- Failover chains: one alias may name several (source, model) targets, tried in
-- order when the earlier ones cannot serve.
--
-- `model_routes` holds exactly one target per alias, which is the right default:
-- a stable name that silently changed destination would break the guarantee
-- that made aliases useful. A chain is therefore opt-in and explicit — the alias
-- still resolves to its first target, and the rest are only used when the
-- earlier ones fail for a reason that belongs to the upstream (rate limit,
-- quota, refused credential, transport), never for a reason that belongs to the
-- request.
--
-- The first target stays in `model_routes` so every existing reader keeps
-- working unchanged; `model_route_targets` records the full ordered chain for
-- aliases that have more than one. Reading a chain is "the route row plus any
-- extra targets", which keeps older databases valid without a data rewrite.
CREATE TABLE model_route_targets (
    alias TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 1),
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    PRIMARY KEY (alias, position)
);

CREATE INDEX model_route_targets_by_source ON model_route_targets (source_id);

-- Deleting a route must delete its chain, otherwise a later alias with the same
-- name would inherit stale fallbacks.
CREATE TRIGGER IF NOT EXISTS model_route_targets_cleanup
AFTER DELETE ON model_routes
BEGIN
    DELETE FROM model_route_targets WHERE alias = OLD.alias;
END;
