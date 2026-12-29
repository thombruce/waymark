-- Repeating todos: every N units from the due date, or N units after done.
-- All three or none (the last column's CHECK). Ticking one makes the next
-- copy; copies share a series (the first's id, no foreign key: it can be
-- deleted), whose done copies are its history.
ALTER TABLE todos ADD COLUMN repeat_every INTEGER CHECK (repeat_every IS NULL OR repeat_every BETWEEN 1 AND 999);
ALTER TABLE todos ADD COLUMN repeat_unit TEXT CHECK (repeat_unit IS NULL OR repeat_unit IN ('day', 'week', 'month', 'year'));
ALTER TABLE todos ADD COLUMN repeat_from TEXT CHECK (
    (repeat_from IS NULL OR repeat_from IN ('due', 'done'))
    AND (repeat_from IS NULL) = (repeat_every IS NULL)
    AND (repeat_from IS NULL) = (repeat_unit IS NULL)
);
ALTER TABLE todos ADD COLUMN series_id INTEGER;
CREATE INDEX todos_series ON todos (series_id);

-- When it was ticked (an ISO date), for a series' history; NULL while open.
ALTER TABLE todos ADD COLUMN done_on TEXT;
