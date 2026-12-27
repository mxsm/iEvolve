-- Optional details of an entry. Only its text is required.
ALTER TABLE memory ADD COLUMN kind TEXT
    CHECK (kind IN ('rule','fact','decision','lesson','source','todo'));
ALTER TABLE memory ADD COLUMN exceptions TEXT CHECK (length(exceptions) BETWEEN 1 AND 500);
ALTER TABLE memory ADD COLUMN proof TEXT CHECK (json_valid(proof));
ALTER TABLE memory ADD COLUMN until TEXT CHECK (until GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]');
-- What brings up a to-do, and the session that showed it on its date.
ALTER TABLE memory ADD COLUMN due TEXT CHECK (due GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]');
ALTER TABLE memory ADD COLUMN place TEXT CHECK (length(place) BETWEEN 1 AND 500);
ALTER TABLE memory ADD COLUMN reminded TEXT;

-- When the user confirmed the entry, when its command last passed, and why it
-- needs checking. Earlier versions saved a date only for entries of the user.
ALTER TABLE memory ADD COLUMN confirmed_at INTEGER;
ALTER TABLE memory ADD COLUMN checked INTEGER;
ALTER TABLE memory ADD COLUMN doubt TEXT CHECK (doubt IN ('gone','failed'));
UPDATE memory SET confirmed_at=created WHERE source='user';
