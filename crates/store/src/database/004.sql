CREATE TABLE memory_settings (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    recall INTEGER NOT NULL CHECK(recall IN (0,1)),
    allow_new INTEGER NOT NULL CHECK(allow_new IN (0,1))
) STRICT;
INSERT INTO memory_settings VALUES(1,1,0);

CREATE TABLE memory (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    topic TEXT NOT NULL CHECK(length(topic) BETWEEN 1 AND 80),
    text TEXT NOT NULL CHECK(length(text) BETWEEN 1 AND 500),
    scope TEXT NOT NULL CHECK(length(scope) BETWEEN 1 AND 200),
    cues TEXT NOT NULL CHECK(json_valid(cues) AND json_type(cues)='array'),
    subject TEXT NOT NULL,
    source TEXT NOT NULL CHECK(source IN ('user','model','outside','evidence')),
    confirmed INTEGER NOT NULL CHECK(confirmed IN (0,1)),
    status TEXT NOT NULL CHECK(status IN ('candidate','active','conflict','retired')),
    pinned INTEGER NOT NULL DEFAULT 0 CHECK(pinned IN (0,1)),
    sharing TEXT NOT NULL CHECK(sharing IN ('local','pending','allowed')),
    created INTEGER NOT NULL DEFAULT (unixepoch()),
    replaces INTEGER REFERENCES memory(id) DEFERRABLE INITIALLY DEFERRED,
    origin TEXT REFERENCES session(id),
    CHECK(confirmed=1 OR status='candidate'),
    CHECK(source<>'user' OR confirmed=1),
    CHECK(source<>'model' OR origin IS NOT NULL)
) STRICT;
CREATE INDEX memory_subject ON memory(subject,status);
CREATE INDEX memory_origin ON memory(origin);
CREATE TRIGGER memory_content BEFORE UPDATE OF id,topic,text,scope,cues,subject,source,created,replaces,origin ON memory
BEGIN
    SELECT RAISE(ABORT,'immutable memory content');
END;
CREATE TRIGGER memory_insert BEFORE INSERT ON memory
WHEN NEW.source<>'user' AND (NEW.status<>'candidate' OR NEW.confirmed<>0)
BEGIN
    SELECT RAISE(ABORT,'confirmation required');
END;

CREATE TABLE memory_use (
    session TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
    run INTEGER NOT NULL,
    entry INTEGER NOT NULL REFERENCES memory(id) ON DELETE CASCADE,
    used INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(session,run,entry)
) STRICT, WITHOUT ROWID;
CREATE INDEX memory_used ON memory_use(entry);
CREATE VIRTUAL TABLE memory_search USING fts5(terms, tokenize="unicode61 tokenchars '_'");
INSERT INTO memory_search(memory_search,rank) VALUES('secure-delete',1);

-- Keep only opaque session identifiers until journal cleanup has succeeded.
CREATE TABLE journal_removal (session TEXT PRIMARY KEY NOT NULL) STRICT;
