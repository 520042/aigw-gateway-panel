-- The models.dev catalogue, as the reference seeds a plugin's `provider.models`.
--
-- The price table keeps only money. A plugin's `models` hook may spread
-- `provider.models[id]` to inherit limits, capabilities and cost; without this
-- table it starts from `{}` and every model it does not spell out itself loses
-- that metadata. The entry is the provider's own model object, reduced to a
-- size bound on import.
CREATE TABLE catalog_models (
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    entry TEXT NOT NULL,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (provider, model)
);
