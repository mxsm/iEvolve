CREATE TABLE evidence_consent (
    singleton INTEGER PRIMARY KEY CHECK (singleton=1),
    enabled INTEGER NOT NULL CHECK (enabled IN (0,1))
) STRICT;

CREATE TABLE evidence (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session TEXT NOT NULL REFERENCES session(id),
    sequence INTEGER NOT NULL CHECK (sequence >= 0),
    collected_at INTEGER NOT NULL DEFAULT (unixepoch()),
    kind TEXT NOT NULL,
    source TEXT NOT NULL,
    important INTEGER GENERATED ALWAYS AS (kind IN ('correction','repair')) STORED,
    body TEXT CHECK (length(body) <= 4000 AND instr(body,char(0)) = 0),
    file TEXT CHECK (length(file)=64 AND file NOT GLOB '*[^0-9a-f]*' AND instr(file,char(0))=0),
    CHECK ((body IS NULL) <> (file IS NULL)),
    CHECK ((kind IN ('goal','requirement','correction') AND source='user')
        OR (kind='paste' AND source='outside')
        OR (kind='refusal' AND source='approval')
        OR (kind IN ('check','repair') AND source='verifier'))
) STRICT;
CREATE INDEX evidence_expiry ON evidence(collected_at);
CREATE INDEX evidence_files ON evidence(file) WHERE file IS NOT NULL;
CREATE TABLE evidence_link (
    memory_id INTEGER NOT NULL,
    evidence_id INTEGER NOT NULL REFERENCES evidence(id) ON DELETE RESTRICT,
    PRIMARY KEY (memory_id, evidence_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX evidence_dependencies ON evidence_link(evidence_id);

CREATE TRIGGER evidence_guard BEFORE INSERT ON evidence
BEGIN
    SELECT RAISE(ABORT,'collection disabled')
        WHERE NOT EXISTS (SELECT 1 FROM evidence_consent WHERE singleton=1 AND enabled=1);
    SELECT RAISE(ABORT,'immutable evidence') WHERE EXISTS (SELECT 1 FROM evidence WHERE id=NEW.id);
END;
CREATE TRIGGER evidence_immutable BEFORE UPDATE ON evidence
BEGIN
    SELECT RAISE(ABORT,'immutable evidence');
END;

CREATE VIRTUAL TABLE evidence_search USING fts5(terms, tokenize="unicode61 tokenchars '_'");
INSERT INTO evidence_search(evidence_search,rank) VALUES('secure-delete',1);
