-- A todo's event: what it's for (packing for the ski trip, a present for
-- the birthday). The account's own (the composite key); deleting the event
-- clears just that. A sub-task without one has its todo's (the view, next);
-- a repeating todo's copies keep it (linked to the event, not a date).
-- As for `stage`: Postgres 18.7 won't alter `todos` while
-- `is_history(todos)` uses its row type, so it and the view go first.
DROP VIEW todo_rows;
DROP FUNCTION is_history(todos);
ALTER TABLE todos ADD COLUMN event_id BIGINT,
    ADD FOREIGN KEY (event_id, user_id) REFERENCES events (id, user_id)
        ON DELETE SET NULL (event_id);
CREATE INDEX todos_event ON todos (event_id) WHERE event_id IS NOT NULL;
CREATE FUNCTION is_history(t todos) RETURNS boolean
LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT t.done AND t.series_id IS NOT NULL
        AND EXISTS (SELECT 1 FROM todos n WHERE n.series_id = t.series_id AND n.id > t.id);
END;
