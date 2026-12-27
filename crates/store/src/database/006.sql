-- Earlier versions put every entry of a conflict on hold. The oldest one
-- applies again until the user chooses.
UPDATE memory SET status='active' WHERE status='conflict'
    AND id IN (SELECT min(id) FROM memory WHERE status='conflict' GROUP BY subject)
    AND NOT EXISTS (SELECT 1 FROM memory other WHERE other.subject=memory.subject AND other.status='active');
