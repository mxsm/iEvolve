-- Earlier approval rows have no comparison binding and cannot select a pack.
-- Only the encrypted run holds receipts, so removing a holdout withdraws them.
CREATE TABLE approval_report (
    approval TEXT PRIMARY KEY REFERENCES approval(id) ON DELETE CASCADE,
    run INTEGER NOT NULL REFERENCES evaluation_run(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision > 0),
    report_sha TEXT NOT NULL CHECK (length(report_sha)=64 AND instr(report_sha,char(0))=0
        AND report_sha NOT GLOB '*[^0-9a-f]*'),
    proven INTEGER NOT NULL CHECK (proven IN (0,1)),
    confirmed_by TEXT CHECK (confirmed_by='user'),
    confirmed_at INTEGER,
    withdrawn_at INTEGER,
    CHECK ((confirmed_by IS NULL) = (confirmed_at IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX approval_by_version ON approval(pack_id,version,created_at);

-- Distinct matches belong to one approval, even after reapproving the same version.
CREATE TABLE pack_trial (
    approval TEXT NOT NULL REFERENCES approval_report(approval) ON DELETE CASCADE,
    task_sha TEXT NOT NULL CHECK (length(task_sha)=64 AND instr(task_sha,char(0))=0
        AND task_sha NOT GLOB '*[^0-9a-f]*'),
    PRIMARY KEY (approval,task_sha)
) STRICT, WITHOUT ROWID;

-- A previous grant cannot cover a new comparison, even if the newer run
-- disappears later. Avoid exposing the earlier claim on list and show.
UPDATE pack_version SET verified_on=NULL,effect_claim='unproven' WHERE effect_claim='positive';
CREATE TRIGGER supersede_approval AFTER INSERT ON evaluation_run
BEGIN
    UPDATE approval_report SET withdrawn_at=unixepoch()
        WHERE withdrawn_at IS NULL AND approval IN (
            SELECT id FROM approval WHERE pack_id=NEW.pack_id AND version=NEW.version
        );
    UPDATE pack_version SET verified_on=NULL,effect_claim='unproven'
        WHERE pack_id=NEW.pack_id AND version=NEW.version;
END;

-- Removing a holdout clears the run's ciphertext. A late update or removal
-- of an older run must leave a newer comparison's claim alone.
CREATE TRIGGER revise_approval AFTER UPDATE OF revision,sealed ON evaluation_run
WHEN NEW.revision<>OLD.revision OR NEW.sealed IS NOT OLD.sealed
BEGIN
    UPDATE approval_report SET withdrawn_at=unixepoch()
        WHERE run=NEW.id AND withdrawn_at IS NULL;
    UPDATE pack_version SET verified_on=NULL,effect_claim='unproven'
        WHERE pack_id=NEW.pack_id AND version=NEW.version AND NOT EXISTS (
            SELECT 1 FROM evaluation_run
            WHERE pack_id=NEW.pack_id AND version=NEW.version AND id>NEW.id
        );
END;

CREATE TRIGGER remove_approval_report AFTER DELETE ON evaluation_run
BEGIN
    UPDATE pack_version SET verified_on=NULL,effect_claim='unproven'
        WHERE pack_id=OLD.pack_id AND version=OLD.version AND NOT EXISTS (
            SELECT 1 FROM evaluation_run
            WHERE pack_id=OLD.pack_id AND version=OLD.version AND id>OLD.id
        );
END;
