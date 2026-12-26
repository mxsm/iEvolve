CREATE TABLE session (
    id TEXT PRIMARY KEY NOT NULL
        CHECK (length(id) BETWEEN 1 AND 128 AND id NOT GLOB '*[^A-Za-z0-9_-]*' AND instr(id, char(0)) = 0),
    forked_from TEXT REFERENCES session(id) ON DELETE SET NULL CHECK (forked_from <> id),
    permission TEXT NOT NULL DEFAULT 'read_only' CHECK (permission IN ('read_only', 'ask', 'auto')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;

CREATE TABLE task (
    id TEXT PRIMARY KEY NOT NULL
        CHECK (length(id) BETWEEN 1 AND 128 AND id NOT GLOB '*[^A-Za-z0-9_-]*' AND instr(id, char(0)) = 0),
    session_id TEXT REFERENCES session(id) ON DELETE SET NULL,
    state TEXT NOT NULL DEFAULT 'open'
        CHECK (state IN ('open', 'needs_fix', 'delivered', 'failed', 'cancelled')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;
CREATE INDEX task_session ON task(session_id, created_at);

CREATE TABLE run (
    id TEXT PRIMARY KEY NOT NULL
        CHECK (length(id) BETWEEN 1 AND 128 AND id NOT GLOB '*[^A-Za-z0-9_-]*' AND instr(id, char(0)) = 0),
    task_id TEXT NOT NULL REFERENCES task(id) ON DELETE CASCADE,
    state TEXT NOT NULL DEFAULT 'preparing'
        CHECK (state IN ('preparing', 'running', 'awaiting', 'collecting', 'verifying', 'done', 'failed', 'cancelled')),
    started_at INTEGER NOT NULL DEFAULT (unixepoch())
) STRICT;
CREATE INDEX run_task ON run(task_id, started_at);

CREATE TABLE step (
    run_id TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL CHECK (seq BETWEEN 0 AND 4294967295),
    tool TEXT NOT NULL CHECK (length(tool) BETWEEN 1 AND 64 AND tool NOT GLOB '*[^a-z0-9_]*' AND instr(tool, char(0)) = 0),
    state TEXT NOT NULL DEFAULT 'intent' CHECK (state IN ('intent', 'done', 'failed', 'unknown')),
    PRIMARY KEY (run_id, seq)
) STRICT, WITHOUT ROWID;
