-- Per-connection automatic check-in. The vendor's daily check-in costs a real
-- request and can require a captcha; the operator asked for a switch on the
-- provider card. Default 1 keeps existing package connections behaving as they
-- did before this column existed.
ALTER TABLE provider_connections ADD COLUMN checkin_enabled INTEGER NOT NULL DEFAULT 1;
