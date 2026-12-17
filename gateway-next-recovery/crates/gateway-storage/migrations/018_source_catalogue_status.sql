-- When the current model list was last refreshed from the platform.
--
-- `updated_at` changes on every edit (name, status, models), so it cannot answer
-- "when was this catalogue fetched". NULL means the list has never been synced
-- from the upstream: it is the manifest's static list or operator-entered names.
ALTER TABLE sources ADD COLUMN models_synced_at INTEGER;
