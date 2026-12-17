-- Manual pick, affinity, account/key binding and turn rules.
--
-- Four additive pieces for one group:
--
--   * a manual group names the one member every request goes to (magpie's
--     `Picked`); stored on the group because it is a single choice;
--   * the affinity mode decides whether a conversation stays on the member that
--     answered it (`off`, `session`, `strict`);
--   * the accounts a group may use, and the gateway keys allowed to call it;
--     both are this machine's, so neither travels in a share document;
--   * ordered rules that send a turn to chosen members first, matched by its
--     estimated length, an image, the reasoning level or the calling agent.
--
-- Nothing here rewrites a row: every group keeps routing as it did until an
-- operator chooses one of these.
ALTER TABLE route_groups ADD COLUMN picked_source_id TEXT;
ALTER TABLE route_groups ADD COLUMN picked_model TEXT;
ALTER TABLE route_groups ADD COLUMN affinity TEXT NOT NULL DEFAULT 'off';

CREATE TABLE IF NOT EXISTS route_group_accounts (
    group_name TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    connection_id TEXT NOT NULL,
    PRIMARY KEY (group_name, position)
);

CREATE INDEX IF NOT EXISTS route_group_accounts_by_connection
    ON route_group_accounts (connection_id);

-- A group bound to gateway keys is theirs alone: a request carrying another key
-- is refused before anything upstream is asked. An empty list means any key.
CREATE TABLE IF NOT EXISTS route_group_keys (
    group_name TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    key_id TEXT NOT NULL,
    PRIMARY KEY (group_name, position)
);

CREATE INDEX IF NOT EXISTS route_group_keys_by_key ON route_group_keys (key_id);

-- One rule: its conditions are ANDed, and its targets go first when it matches.
-- An empty condition (min_tokens 0, images 0, effort NULL, agents '') makes the
-- rule always match; the save path refuses that, because an always-on rule is
-- just a reordering and would hide the real reason a member goes first.
CREATE TABLE IF NOT EXISTS route_group_rules (
    group_name TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    min_tokens INTEGER NOT NULL DEFAULT 0 CHECK (min_tokens >= 0),
    images INTEGER NOT NULL DEFAULT 0 CHECK (images IN (0, 1)),
    effort TEXT,
    agents TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (group_name, position)
);

CREATE TABLE IF NOT EXISTS route_group_rule_targets (
    group_name TEXT NOT NULL,
    rule_position INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    PRIMARY KEY (group_name, rule_position, position)
);

-- A conversation stays on the member that answered it, so the vendor's prompt
-- cache is read again. Keyed by the group and the conversation id the caller
-- named (or the opening it repeats); older than a day is free to route afresh.
CREATE TABLE IF NOT EXISTS group_affinity (
    group_name TEXT NOT NULL,
    conversation TEXT NOT NULL,
    source_id TEXT NOT NULL,
    model TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (group_name, conversation)
);

CREATE INDEX IF NOT EXISTS group_affinity_updated ON group_affinity (updated_at);

CREATE TRIGGER IF NOT EXISTS route_group_accounts_cleanup
AFTER DELETE ON route_groups
BEGIN
    DELETE FROM route_group_accounts WHERE group_name = OLD.name;
END;

CREATE TRIGGER IF NOT EXISTS route_group_keys_cleanup
AFTER DELETE ON route_groups
BEGIN
    DELETE FROM route_group_keys WHERE group_name = OLD.name;
END;

CREATE TRIGGER IF NOT EXISTS route_group_rules_cleanup
AFTER DELETE ON route_groups
BEGIN
    DELETE FROM route_group_rules WHERE group_name = OLD.name;
    DELETE FROM route_group_rule_targets WHERE group_name = OLD.name;
END;

CREATE TRIGGER IF NOT EXISTS group_affinity_cleanup
AFTER DELETE ON route_groups
BEGIN
    DELETE FROM group_affinity WHERE group_name = OLD.name;
END;
