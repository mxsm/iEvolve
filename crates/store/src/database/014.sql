-- A task in a session that has supplied learning input can only go to
-- practice. Keep this decision after evidence expiry or evaluation removal.
ALTER TABLE session ADD COLUMN evaluation_split TEXT
    CHECK (evaluation_split IN ('practice','holdout'));

UPDATE session SET evaluation_split='practice' WHERE id IN (
    SELECT origin FROM memory WHERE origin IS NOT NULL
    UNION SELECT session FROM evidence JOIN evidence_link ON evidence.id=evidence_link.evidence_id
    UNION SELECT session FROM evidence JOIN pack_evidence ON evidence.id=pack_evidence.evidence_id
);

CREATE TRIGGER session_split_fixed BEFORE UPDATE OF evaluation_split ON session
WHEN OLD.evaluation_split IS NOT NULL AND OLD.evaluation_split IS NOT NEW.evaluation_split
BEGIN
    SELECT RAISE(ABORT,'session split already assigned');
END;

-- A conflicting assignment aborts the entire insert, including a late
-- attempt to attach evidence to an existing memory or pack.
CREATE TRIGGER memory_origin_split AFTER INSERT ON memory WHEN NEW.origin IS NOT NULL
BEGIN
    UPDATE session SET evaluation_split='practice' WHERE id=NEW.origin;
END;
CREATE TRIGGER memory_evidence_split AFTER INSERT ON evidence_link
BEGIN
    UPDATE session SET evaluation_split='practice'
    WHERE id=(SELECT session FROM evidence WHERE id=NEW.evidence_id);
END;
CREATE TRIGGER pack_evidence_split AFTER INSERT ON pack_evidence
BEGIN
    UPDATE session SET evaluation_split='practice'
    WHERE id=(SELECT session FROM evidence WHERE id=NEW.evidence_id);
END;
