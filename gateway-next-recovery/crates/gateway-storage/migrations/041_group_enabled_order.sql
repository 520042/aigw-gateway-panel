-- Groups gain a switch and a place in the list.
--
-- A group switched off stays in the list with its members (the reference keeps
-- one switched off rather than deleting it), but the gateway refuses calls that
-- name it instead of silently routing elsewhere. `position` orders the page and
-- `/v1/models`; an existing database keeps the name order it had by starting
-- every row at 0.
ALTER TABLE route_groups ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1;
ALTER TABLE route_groups ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
