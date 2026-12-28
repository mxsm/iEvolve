-- Give existing sessions a full retention interval from this upgrade.
ALTER TABLE session ADD COLUMN journal_since INTEGER NOT NULL DEFAULT 0;
UPDATE session SET journal_since=unixepoch() WHERE erased=0;
