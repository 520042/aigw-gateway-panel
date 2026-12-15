-- Additive: the vendor's credit multiplier for a model (magpie rate / Qoder
-- price_factor / WorkBuddy "x0.03"). 0 = none given. Never inferred from free.
ALTER TABLE provider_connection_models ADD COLUMN rate REAL NOT NULL DEFAULT 0;
