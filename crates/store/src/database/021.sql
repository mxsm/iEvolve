-- A memory_use row protects prepared text (including a local segment that
-- never reached a provider). Only an observed final request proves dispatch.
-- Older loads have no selection row and remain explicitly historical.
CREATE TABLE IF NOT EXISTS memory_selection (
    session TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    run INTEGER NOT NULL,
    entry INTEGER NOT NULL REFERENCES memory(id) ON DELETE CASCADE,
    reason TEXT NOT NULL CHECK(reason IN
        ('task','pinned','project','due','cue','reload','correction','search','read','history')),
    local INTEGER NOT NULL CHECK(local IN (0, 1)),
    revision TEXT NOT NULL CHECK(length(revision)=64),
    delivered INTEGER NOT NULL DEFAULT 0 CHECK(delivered IN (0, 1)),
    snapshot TEXT,
    inputs_sha256 TEXT,
    PRIMARY KEY(session,run,entry),
    CHECK((snapshot IS NULL AND inputs_sha256 IS NULL) OR
         (delivered=1 AND snapshot IS NOT NULL AND length(snapshot)=40
          AND inputs_sha256 IS NOT NULL AND length(inputs_sha256)=64))
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS memory_selection_source ON memory_selection(entry);
