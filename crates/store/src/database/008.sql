-- Loading an entry is not a use. Only a reference by the agent counts, so
-- uses recorded by earlier versions no longer affect the ranking.
ALTER TABLE memory_use ADD COLUMN cited INTEGER;
