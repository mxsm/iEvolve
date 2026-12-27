-- This trigger must also work when the optional learning code and its
-- retrospective tables are absent. A removed source can never be relinked
-- to make that version eligible again.
CREATE TABLE pack_withdrawal (
    pack_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    marker TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
    selected INTEGER,
    selected_claim TEXT,
    PRIMARY KEY (pack_id,version),
    FOREIGN KEY (pack_id,version) REFERENCES pack_version(pack_id,version) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TRIGGER withdraw_pack_source BEFORE DELETE ON pack_evidence
BEGIN
    INSERT INTO pack_withdrawal(pack_id,version,selected,selected_claim)
        SELECT v.pack_id,v.version,other.version,other.effect_claim
        FROM pack_version v JOIN pack p ON p.id=v.pack_id
        LEFT JOIN pack_version other ON other.pack_id=p.id
            AND other.version=p.active_version AND other.version<>v.version
        WHERE v.pack_id=OLD.pack_id AND v.version=OLD.version AND v.source='review'
        ON CONFLICT(pack_id,version) DO NOTHING;
END;

-- Several links can disappear together. The first withdrawal closes both
-- the current selection and any pinned retired copy exactly once.
CREATE TRIGGER suspend_withdrawn_pack AFTER INSERT ON pack_withdrawal
BEGIN
    INSERT INTO approval(id,pack_id,version,content_sha,scope,decision,decided_by)
        SELECT NEW.marker,pack_id,version,content_sha,'project','suspend','rule'
        FROM pack_version WHERE pack_id=NEW.pack_id AND version=NEW.version
        AND state IN ('active','canary','retired');
    UPDATE approval_report SET withdrawn_at=unixepoch()
        WHERE withdrawn_at IS NULL AND approval IN (
            SELECT id FROM approval WHERE pack_id=NEW.pack_id AND version=NEW.version
        );
    UPDATE pack SET active_version=NULL WHERE id=NEW.pack_id AND active_version=NEW.version;
    UPDATE pack_version SET verified_on=NULL,effect_claim='unproven',
        state=CASE WHEN state IN ('active','canary','retired') THEN 'suspended' ELSE state END
        WHERE pack_id=NEW.pack_id AND version=NEW.version;
END;
