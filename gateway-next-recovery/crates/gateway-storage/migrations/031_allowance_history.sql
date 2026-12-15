-- Additive: the last reading per connection per hour, beside the current-value
-- cache in `connection_allowances`.
--
-- 030 deliberately kept only the newest reading, and said so: every reader
-- wanted "what does it say now". That left the console unable to answer two
-- questions an operator actually asks — "is this allowance going down at all"
-- and "will this expire with most of it unspent". Both need the shape over
-- time, not one sample.
--
-- Nothing here is read by routing. An empty table changes no behaviour, and a
-- deployment that never enables a reader simply never fills it.
--
-- One row per (connection, hour): the 5-minute refresh writes about twelve
-- samples an hour and the last one wins. Hourly rather than daily because some
-- platforms reset on a 5-hour or daily window, and a daily bucket would erase
-- the very reset the trend is meant to show.
--
-- `left_share` and `expires_at` mirror the normalised reading, not the raw
-- windows: a window the vendor marks `aside` does not gate the account, so
-- including it would make the curve jump for a number that never affects a
-- routing decision. NULL means "the vendor gave no share", which is different
-- from zero and must stay distinguishable in the chart.
CREATE TABLE connection_allowance_history (
    connection_id TEXT NOT NULL,
    hour INTEGER NOT NULL CHECK (hour >= 0),
    read_at INTEGER NOT NULL CHECK (read_at >= 0),
    left_share REAL,
    expires_at INTEGER,
    spent INTEGER NOT NULL CHECK (spent IN (0, 1)),
    balance REAL,
    balance_unit TEXT,
    PRIMARY KEY (connection_id, hour)
);

-- The prune deletes by hour across every connection, so the index leads with
-- hour. The primary key's leading column is `connection_id`, which cannot
-- serve that scan.
CREATE INDEX connection_allowance_history_by_hour ON connection_allowance_history (hour);
