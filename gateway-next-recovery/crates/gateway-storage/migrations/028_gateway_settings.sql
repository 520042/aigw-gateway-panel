-- Additive: operator-editable gateway settings (key/value).
--
-- An absent key means "fall back to the environment variable or the built-in
-- default", so a fresh database preserves every existing deployment. No
-- credential is stored here; the values are validated URLs / flags only.
CREATE TABLE gateway_settings (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL CHECK (updated_at >= 0)
);
