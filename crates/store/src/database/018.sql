-- A task belongs to the grant it ran under. Keep history after a comparison
-- is withdrawn, without storing the task identifier or measurement details.
CREATE TABLE pack_use (
    number INTEGER PRIMARY KEY AUTOINCREMENT CHECK (number > 0),
    approval TEXT NOT NULL REFERENCES approval(id) ON DELETE CASCADE,
    task_sha TEXT NOT NULL CHECK (length(task_sha)=64 AND instr(task_sha,char(0))=0
        AND task_sha NOT GLOB '*[^0-9a-f]*'),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    sealed BLOB NOT NULL,
    UNIQUE (approval,task_sha)
) STRICT;
CREATE INDEX pack_use_recent ON pack_use(approval,number DESC);
