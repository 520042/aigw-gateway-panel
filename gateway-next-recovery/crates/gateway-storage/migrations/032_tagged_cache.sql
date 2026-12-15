-- Additive: the last valid GitHub-tagged catalogue, beside the curated one in
-- plugin_market_cache. It is ~8 MB, so it is kept on disk for two reasons:
-- a restart does not re-download it, and a slow line still shows the previous
-- copy instead of an error. Nothing reads this for routing or install; it is
-- discovery metadata only.
CREATE TABLE plugin_tagged_cache (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    payload TEXT NOT NULL,
    source_url TEXT NOT NULL,
    fetched_at INTEGER NOT NULL CHECK (fetched_at >= 0)
);
