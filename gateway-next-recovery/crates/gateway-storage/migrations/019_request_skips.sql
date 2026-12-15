-- Candidates the router skipped before choosing an outbound account.
--
-- An attempt is a call that actually left the gateway. A skip is a pool member
-- that was deliberately not tried (currently: an account cooling down for this
-- source). Keeping them apart is what stops "why did it take two attempts" from
-- being answered with a candidate that never produced a response.
CREATE TABLE request_skips (
    request_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    source_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    reason TEXT NOT NULL,
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    PRIMARY KEY (request_id, position)
);

CREATE INDEX request_skips_by_request ON request_skips (request_id, position);
