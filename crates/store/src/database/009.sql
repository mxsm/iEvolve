-- Evidence and notes keep the session they came from after its conversation
-- was erased.
ALTER TABLE session ADD COLUMN erased INTEGER NOT NULL DEFAULT 0 CHECK (erased IN (0,1));
