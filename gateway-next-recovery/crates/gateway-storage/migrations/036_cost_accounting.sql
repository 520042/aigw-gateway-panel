-- Cost accounting: what a request cost, and where the price came from.
--
-- A price has two sources, in this order (magpie's rule):
--   1. the model catalogue the connection serves: a plugin's `models` entry may
--      declare `cost` (US$ per million tokens);
--   2. the models.dev snapshot (see `model_prices`), keyed by provider and model.
--
-- `cost_usd` is written per request, once, from the price known at the time.
-- A later price change therefore does not rewrite history — the same as any
-- bill. NULL means no price was known, not zero cost.

ALTER TABLE requests ADD COLUMN cost_usd REAL;

-- The catalogue's own price, when it declared one. NULL = not declared; the
-- models.dev snapshot may still cover it.
ALTER TABLE provider_connection_models ADD COLUMN cost_input REAL;
ALTER TABLE provider_connection_models ADD COLUMN cost_output REAL;
ALTER TABLE provider_connection_models ADD COLUMN cost_cache_read REAL;
ALTER TABLE provider_connection_models ADD COLUMN cost_cache_write REAL;

-- The models.dev snapshot, reduced to prices and keyed by the vendor's own ids.
--
-- `provider` is the plugin's/adapter's provider id. The empty string is the
-- provider-agnostic row: it exists only when every provider that lists that
-- model id agrees on the price, so using it cannot pick one vendor's price for
-- another's model. `input` is required; the other three are NULL when the source
-- did not price that bucket.
CREATE TABLE model_prices (
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    input REAL NOT NULL,
    output REAL,
    cache_read REAL,
    cache_write REAL,
    currency TEXT NOT NULL,
    source TEXT NOT NULL,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (provider, model)
);
