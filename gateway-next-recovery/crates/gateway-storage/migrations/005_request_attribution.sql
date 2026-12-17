-- Request attribution: which client key issued a call.
--
-- Opaque key id only, never the token, prompt or response body. Nullable because
-- admin-console calls and verification probes have no client key, and existing
-- rows predate this column.
ALTER TABLE requests ADD COLUMN key_id TEXT;

CREATE INDEX requests_by_key ON requests(key_id, created_at);
