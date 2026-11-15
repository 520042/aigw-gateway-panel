-- Lease timestamp for running verification jobs.
--
-- A job that enters `running` records when it was claimed. If the worker dies
-- or its completion write fails, the row would otherwise stay `running`
-- forever and permanently occupy a worker slot (two such rows exhaust the
-- global capacity). The claim path reclaims jobs whose lease expired; a job
-- that was reclaimed is recorded as failed rather than silently re-probed, so
-- the upstream is never re-queried just to repair the queue.
ALTER TABLE verification_jobs ADD COLUMN running_at INTEGER;

-- Existing running rows have no lease; treat them as expired so a restart can
-- reclaim them instead of leaving them stuck.
UPDATE verification_jobs SET running_at = 0 WHERE status = 'running';
