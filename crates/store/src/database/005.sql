ALTER TABLE memory_settings ADD COLUMN tools INTEGER NOT NULL DEFAULT 0 CHECK(tools IN (0,1));

-- Topic titles can disclose private information even when the entry body
-- wasn't loaded. Keep provenance without counting a directory hit as use.
CREATE TABLE memory_directory (
    session TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    entry INTEGER NOT NULL REFERENCES memory(id) ON DELETE CASCADE,
    PRIMARY KEY(session,entry)
) STRICT, WITHOUT ROWID;
