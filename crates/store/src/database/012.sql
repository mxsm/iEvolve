CREATE TABLE pack (
    id TEXT PRIMARY KEY NOT NULL
        CHECK (length(id) BETWEEN 1 AND 64 AND id NOT GLOB '*[^A-Za-z0-9_-]*' AND instr(id,char(0))=0),
    title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 4096 AND instr(title,char(0))=0),
    active_version INTEGER,
    FOREIGN KEY (id, active_version) REFERENCES pack_version(pack_id, version)
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE pack_version (
    pack_id TEXT NOT NULL REFERENCES pack(id) ON DELETE CASCADE,
    version INTEGER NOT NULL CHECK (version BETWEEN 1 AND 4294967295),
    title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 4096 AND instr(title,char(0))=0),
    content_sha TEXT NOT NULL REFERENCES blob(hash),
    parent_version INTEGER CHECK (parent_version < version),
    -- The optional learning tables can lose a review or replace an offer.
    -- Keep their original numbers even after the source has been removed.
    source TEXT NOT NULL,
    offer_id INTEGER CHECK (offer_id > 0),
    review_id INTEGER CHECK (review_id > 0),
    state TEXT NOT NULL DEFAULT 'draft' CHECK (state IN
        ('draft','practiced','behavior_verified','canary','active','suspended','retired','rejected')),
    effect_claim TEXT NOT NULL DEFAULT 'unproven' CHECK (effect_claim IN ('unproven','positive','negative')),
    verified_on TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (pack_id, version),
    UNIQUE (pack_id, version, content_sha),
    FOREIGN KEY (pack_id, parent_version) REFERENCES pack_version(pack_id, version),
    CHECK ((source='user' AND offer_id IS NULL AND review_id IS NULL)
        OR (source='review' AND offer_id IS NOT NULL AND review_id IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX pack_version_offer ON pack_version(offer_id, version);
CREATE INDEX pack_version_review ON pack_version(review_id);

CREATE TRIGGER pack_version_fixed
BEFORE UPDATE OF pack_id,version,title,content_sha,parent_version,source,offer_id,review_id,created_at ON pack_version
BEGIN
    SELECT RAISE(ABORT,'immutable pack version');
END;
-- INSERT OR REPLACE would otherwise bypass the update trigger.
CREATE TRIGGER pack_version_insert BEFORE INSERT ON pack_version
WHEN EXISTS (SELECT 1 FROM pack_version WHERE pack_id=NEW.pack_id AND version=NEW.version)
BEGIN
    SELECT RAISE(ABORT,'immutable pack version');
END;

CREATE TABLE approval (
    id TEXT PRIMARY KEY NOT NULL,
    pack_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    content_sha TEXT NOT NULL,
    scope TEXT NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN ('approve','reject','rollback','suspend')),
    decided_by TEXT NOT NULL CHECK (decided_by IN ('user','rule')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    CHECK (decided_by='user' OR decision='suspend'),
    FOREIGN KEY (pack_id, version, content_sha)
        REFERENCES pack_version(pack_id, version, content_sha) ON DELETE CASCADE
) STRICT;

-- Links prevent expiry in every build. Explicit deletion removes the links
-- without deleting the versions that cited the evidence.
CREATE TABLE pack_evidence (
    pack_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    evidence_id INTEGER NOT NULL REFERENCES evidence(id) ON DELETE CASCADE,
    PRIMARY KEY (pack_id, version, evidence_id),
    FOREIGN KEY (pack_id, version) REFERENCES pack_version(pack_id, version) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX pack_evidence_source ON pack_evidence(evidence_id);
