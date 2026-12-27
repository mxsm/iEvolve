-- One approval can be confirmed later. The snapshot authenticates the
-- selected version, author, report references, evidence IDs and any reason.
CREATE TABLE pack_decision (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    decision TEXT NOT NULL REFERENCES approval(id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN ('approve','confirm','reject','disable','rollback')),
    sealed BLOB NOT NULL,
    UNIQUE(decision,action)
) STRICT;

-- Migrations also run without learning, before the project cipher is open.
-- Only these pre-existing user decisions need a one-time encrypted snapshot.
CREATE TABLE pack_decision_import (
    decision TEXT PRIMARY KEY REFERENCES approval(id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
INSERT INTO pack_decision_import
SELECT a.id FROM approval a JOIN approval_report b ON b.approval=a.id
WHERE a.scope='project' AND a.decision='approve' AND a.decided_by='user';
