-- Older steps carry no retry information. Require a check before repeating them.
ALTER TABLE step ADD COLUMN retry TEXT NOT NULL DEFAULT 'check_first'
    CHECK (retry IN ('repeatable', 'check_first'));

CREATE TABLE blob (
    hash TEXT PRIMARY KEY NOT NULL
        CHECK (length(hash) = 64 AND hash NOT GLOB '*[^0-9a-f]*' AND instr(hash, char(0)) = 0)
) STRICT;

-- Only the credential identifier belongs in this table.
CREATE TABLE store_key (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    id TEXT NOT NULL
        CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*' AND instr(id, char(0)) = 0)
) STRICT;
