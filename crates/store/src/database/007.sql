-- A session that loaded an older version needs to find the current one.
ALTER TABLE memory ADD COLUMN replaced_by INTEGER REFERENCES memory(id) ON DELETE SET NULL;
UPDATE memory SET replaced_by=(SELECT min(next.id) FROM memory next WHERE next.replaces=memory.id)
    WHERE status='retired';
CREATE INDEX memory_next ON memory(replaced_by);
