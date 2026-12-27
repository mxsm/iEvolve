-- Earlier permissions did not mention later edits. NULL means that the user
-- has not been asked about them yet.
ALTER TABLE evidence_consent ADD COLUMN edits INTEGER CHECK (edits IN (0,1));

-- Files that the agent changed, and the project snapshot with the content to
-- compare them with. NULL means that a write is in progress.
CREATE TABLE agent_file (
    path TEXT NOT NULL CHECK (length(path) BETWEEN 1 AND 4096),
    session TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    message INTEGER NOT NULL CHECK (message > 0),
    sequence INTEGER NOT NULL CHECK (sequence >= 0),
    snapshot TEXT CHECK (length(snapshot)=40 AND snapshot NOT GLOB '*[^0-9a-f]*'),
    changed INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (path, session)
) STRICT, WITHOUT ROWID;
CREATE INDEX agent_file_session ON agent_file(session);

-- The allowed kinds are part of the table, so a new kind needs a new table.
CREATE TABLE evidence_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session TEXT NOT NULL REFERENCES session(id),
    sequence INTEGER NOT NULL CHECK (sequence >= 0),
    collected_at INTEGER NOT NULL DEFAULT (unixepoch()),
    kind TEXT NOT NULL,
    source TEXT NOT NULL,
    important INTEGER GENERATED ALWAYS AS (kind IN ('correction','repair','edit')) STORED,
    body TEXT CHECK (length(body) <= 4000 AND instr(body,char(0)) = 0),
    file TEXT CHECK (length(file)=64 AND file NOT GLOB '*[^0-9a-f]*' AND instr(file,char(0))=0),
    CHECK ((body IS NULL) <> (file IS NULL)),
    CHECK ((kind IN ('goal','requirement','correction') AND source='user')
        OR (kind='paste' AND source='outside')
        OR (kind='refusal' AND source='approval')
        OR (kind='edit' AND source='project')
        OR (kind IN ('check','repair') AND source='verifier'))
) STRICT;
-- Numbers of deleted evidence must not be used again.
INSERT INTO sqlite_sequence(name,seq) SELECT 'evidence_new',seq FROM sqlite_sequence WHERE name='evidence';
INSERT INTO evidence_new(id,session,sequence,collected_at,kind,source,body,file)
    SELECT id,session,sequence,collected_at,kind,source,body,file FROM evidence;
CREATE TABLE evidence_link_new (
    memory_id INTEGER NOT NULL,
    evidence_id INTEGER NOT NULL REFERENCES evidence_new(id) ON DELETE RESTRICT,
    PRIMARY KEY (memory_id, evidence_id)
) STRICT, WITHOUT ROWID;
INSERT INTO evidence_link_new SELECT memory_id,evidence_id FROM evidence_link;
DROP TABLE evidence_link;
DROP TABLE evidence;
ALTER TABLE evidence_new RENAME TO evidence;
ALTER TABLE evidence_link_new RENAME TO evidence_link;
CREATE INDEX evidence_expiry ON evidence(collected_at);
CREATE INDEX evidence_files ON evidence(file) WHERE file IS NOT NULL;
CREATE INDEX evidence_dependencies ON evidence_link(evidence_id);

CREATE TRIGGER evidence_guard BEFORE INSERT ON evidence
BEGIN
    SELECT RAISE(ABORT,'collection disabled')
        WHERE NOT EXISTS (SELECT 1 FROM evidence_consent
            WHERE singleton=1 AND enabled=1 AND (NEW.kind<>'edit' OR edits=1));
    SELECT RAISE(ABORT,'immutable evidence') WHERE EXISTS (SELECT 1 FROM evidence WHERE id=NEW.id);
END;
CREATE TRIGGER evidence_immutable BEFORE UPDATE ON evidence
BEGIN
    SELECT RAISE(ABORT,'immutable evidence');
END;
