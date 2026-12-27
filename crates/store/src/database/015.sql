-- An origin and its equivalent patches retain one family across removal
-- and reimport. The family contains only permanent holdout digests.
CREATE TABLE evaluation_family (
    digest TEXT PRIMARY KEY REFERENCES evaluation_split(digest),
    family TEXT NOT NULL REFERENCES evaluation_split(digest)
) STRICT, WITHOUT ROWID;
CREATE INDEX evaluation_family_members ON evaluation_family(family);
INSERT INTO evaluation_family
    SELECT source_sha,source_sha FROM evaluation WHERE split='holdout'
    UNION SELECT change_sha,source_sha FROM evaluation WHERE split='holdout';

CREATE TRIGGER evaluation_bind_family AFTER INSERT ON evaluation WHEN NEW.split='holdout'
BEGIN
    INSERT INTO evaluation_family(digest,family)
        VALUES(NEW.source_sha,NEW.source_sha),(NEW.change_sha,NEW.source_sha)
        ON CONFLICT(digest) DO NOTHING;
    UPDATE evaluation_family SET family=(SELECT family FROM evaluation_family WHERE digest=NEW.source_sha)
        WHERE family=(SELECT family FROM evaluation_family WHERE digest=NEW.change_sha);
END;

-- Count each allocation once against its change digest. Summing the family
-- also covers two previously independent histories linked by a later import.
CREATE TABLE evaluation_usage (
    pack_id TEXT NOT NULL,
    digest TEXT NOT NULL REFERENCES evaluation_family(digest),
    uses INTEGER NOT NULL CHECK (uses BETWEEN 1 AND 3),
    PRIMARY KEY (pack_id,digest)
) STRICT, WITHOUT ROWID;

CREATE TABLE evaluation_run (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    pack_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    content_sha TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision>0),
    sealed BLOB,
    FOREIGN KEY (pack_id,version,content_sha)
        REFERENCES pack_version(pack_id,version,content_sha) ON DELETE CASCADE
) STRICT;
CREATE INDEX evaluation_run_latest ON evaluation_run(pack_id,version,id);

CREATE TABLE evaluation_run_task (
    run INTEGER NOT NULL REFERENCES evaluation_run(id) ON DELETE CASCADE,
    task INTEGER NOT NULL REFERENCES evaluation(id) ON DELETE CASCADE,
    PRIMARY KEY (run,task)
) STRICT, WITHOUT ROWID;
CREATE INDEX evaluation_run_by_task ON evaluation_run_task(task);

-- Withdraw the entire batch. Leave the latest ID visible to the lookup so
-- that removing a failed comparison cannot restore an earlier success.
CREATE TRIGGER evaluation_withdraw BEFORE DELETE ON evaluation
BEGIN
    UPDATE evaluation_run SET sealed=NULL
        WHERE id IN (SELECT run FROM evaluation_run_task WHERE task=OLD.id);
    DELETE FROM evaluation_run_task
        WHERE run IN (SELECT run FROM evaluation_run_task WHERE task=OLD.id);
END;
