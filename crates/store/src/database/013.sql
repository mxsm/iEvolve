-- Both the original source and the canonical change keep their split after
-- task removal. No task text, path or source name belongs in this table.
CREATE TABLE evaluation_split (
    digest TEXT PRIMARY KEY CHECK (length(digest)=64 AND instr(digest,char(0))=0
        AND digest NOT GLOB '*[^0-9a-f]*'),
    split TEXT NOT NULL CHECK (split IN ('practice','holdout')),
    UNIQUE (digest,split)
) STRICT, WITHOUT ROWID;

CREATE TABLE evaluation (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    split TEXT NOT NULL,
    class TEXT NOT NULL CHECK (class IN ('positive','negative','regression')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    source_sha TEXT NOT NULL UNIQUE,
    change_sha TEXT NOT NULL UNIQUE,
    sealed BLOB NOT NULL,
    FOREIGN KEY (source_sha,split) REFERENCES evaluation_split(digest,split),
    FOREIGN KEY (change_sha,split) REFERENCES evaluation_split(digest,split)
) STRICT;
