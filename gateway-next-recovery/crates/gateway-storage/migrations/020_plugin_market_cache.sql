-- Last valid community plugin registry, kept as raw JSON.
--
-- The market is data, not code: this table stores what the trusted directory
-- returned so an offline gateway can still browse it. It carries no plugin code
-- and no credential; installation/enabling is a separate, explicit action.
CREATE TABLE plugin_market_cache (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    payload TEXT NOT NULL,
    source_url TEXT NOT NULL,
    fetched_at INTEGER NOT NULL CHECK (fetched_at >= 0)
);
