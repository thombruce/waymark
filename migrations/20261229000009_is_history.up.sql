-- Whether a todo is a repeating todo's history: a done copy with a newer
-- copy in its series (copies' ids grow). The one definition, for every
-- query that leaves history out (as `is_history(t)`). Its body is bound
-- when it's created (BEGIN ATOMIC), to this schema's `todos`.
-- ponytail: not inlined (its EXISTS keeps the planner from it), so it's a
-- call per row: ~15ms for 5,000 todos, against ~3ms inlined. If that ever
-- shows, compute it in the view with a LATERAL join instead.
CREATE FUNCTION is_history(t todos) RETURNS boolean
LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT t.done AND t.series_id IS NOT NULL
        AND EXISTS (SELECT 1 FROM todos n WHERE n.series_id = t.series_id AND n.id > t.id);
END;
