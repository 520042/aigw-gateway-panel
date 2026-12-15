-- Who asked and why, for each request.
--
-- Magpie's `X-Magpie-Agent` names the agent that made a call and
-- `X-Magpie-Purpose` says what it was for (a cache keep-alive, for example).
-- They are caller-supplied labels, bounded and stripped by the entry, and they
-- never contain a prompt or a credential. Null means the caller did not say.
ALTER TABLE requests ADD COLUMN purpose TEXT;
ALTER TABLE requests ADD COLUMN agent TEXT;
