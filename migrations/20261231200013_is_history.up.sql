-- History, defined once: a repeating todo's done copy with a newer one in
-- its series. Its body is bound at creation (`BEGIN ATOMIC`) to this
-- schema's `todos`. Postgres (18.7, not 18.4) won't alter `todos` while
-- this uses its row type: a migration altering `todos` drops this (and
-- `todo_rows`) first and makes them again after.
-- ponytail: not inlined (its EXISTS keeps the planner from it), so it's a
-- call per row: ~15ms for 5,000 todos, against ~3ms inlined. If that ever
-- shows, compute it in `todo_rows` with a LATERAL join instead.
CREATE FUNCTION is_history(t todos) RETURNS boolean
LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT t.done AND t.series_id IS NOT NULL
        AND EXISTS (SELECT 1 FROM todos n WHERE n.series_id = t.series_id AND n.id > t.id);
END;
