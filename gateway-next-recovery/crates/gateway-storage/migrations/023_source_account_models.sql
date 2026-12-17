-- Additive: which models each bound account actually listed during an explicit
-- all-account sync. `source_models` remains the source-level union; this table
-- keeps the account dimension so a failed/smaller account does not erase models
-- another account still serves.
CREATE TABLE source_account_models (
    source_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    model TEXT NOT NULL,
    seen_at INTEGER NOT NULL,
    PRIMARY KEY (source_id, account_id, model),
    FOREIGN KEY (source_id) REFERENCES sources(id) ON DELETE CASCADE
);

CREATE INDEX source_account_models_by_source ON source_account_models(source_id, account_id);