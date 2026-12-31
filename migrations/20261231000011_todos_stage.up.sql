-- The steps before done, for the board: to do, or in progress. Done is its
-- own column (`done`), the special state where ticking's rules apply, so a
-- stage is never "done"; a done todo keeps the stage it had, to go back to
-- if it's unticked. A fixed CHECK to start; a table of each account's own
-- stages when they're user-defined.
-- Postgres (18.7, not 18.4) won't alter `todos` while `is_history(todos)`
-- uses its row type, so the function (and the view on it) go first and
-- come back after: the function here, the view with `stage` next.
DROP VIEW todo_rows;
DROP FUNCTION is_history(todos);
ALTER TABLE todos ADD COLUMN stage TEXT NOT NULL DEFAULT 'todo'
    CHECK (stage IN ('todo', 'doing'));
CREATE FUNCTION is_history(t todos) RETURNS boolean
LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT t.done AND t.series_id IS NOT NULL
        AND EXISTS (SELECT 1 FROM todos n WHERE n.series_id = t.series_id AND n.id > t.id);
END;
