-- `todo_rows(user_id)`, every query's todos: a function of the account,
-- a recursive walk down each of that account's trees (so only its todos),
-- from the top-level todos. Each todo takes its date, its place or kind,
-- and its event from the nearest ancestor with one (its own first); its
-- parent's columns are the parent's effective ones (what "Same as" means).
-- History, a repeating todo's done copy, takes its whole subtree with it
-- (`under_history`: any ancestor is history). `depth` is 0 at the top;
-- `lineage` is the ids from the top down to itself (so a tag on any
-- ancestor is a todo's too); `list_path` orders a list depth first, each
-- todo after its parent, siblings by position. `todo_rows.owner`, so a
-- `todos` column of that name could never take its place. Each join also
-- matches `user_id` (the foreign keys make that so anyway): it lets the
-- account's filter reach the joined tables, so a list doesn't scan every
-- account's todos for its parents.
CREATE FUNCTION todo_rows(owner BIGINT) RETURNS TABLE (
    id BIGINT, title TEXT, done BOOLEAN, done_on DATE, due DATE, "position" BIGINT,
    place_id BIGINT, place TEXT, kind_id BIGINT, kind TEXT, parent_id BIGINT, parent TEXT,
    effective_due DATE, effective_place_id BIGINT, effective_kind_id BIGINT,
    parent_place TEXT, parent_kind TEXT,
    repeat_every BIGINT, repeat_unit TEXT, repeat_from TEXT, series_id BIGINT, tags TEXT,
    under_history BOOLEAN, current BOOLEAN, list_path BIGINT[], user_id BIGINT, stage TEXT,
    event_id BIGINT, effective_event_id BIGINT, event TEXT, parent_event TEXT,
    depth INTEGER, lineage BIGINT[]
)
LANGUAGE sql STABLE
BEGIN ATOMIC
    WITH RECURSIVE tree (id, depth, lineage, list_path, due, place_id, kind_id, event_id,
                         history, under_history) AS (
        SELECT t.id, 0, ARRAY[t.id], ARRAY[t."position", t.id],
            t.due, t.place_id, t.kind_id, t.event_id, is_history(t), false
        FROM todos t WHERE t.user_id = todo_rows.owner AND t.parent_id IS NULL
        UNION ALL
        SELECT c.id, tr.depth + 1, tr.lineage || c.id, tr.list_path || ARRAY[c."position", c.id],
            COALESCE(c.due, tr.due),
            CASE WHEN c.place_id IS NULL AND c.kind_id IS NULL THEN tr.place_id ELSE c.place_id END,
            CASE WHEN c.place_id IS NULL AND c.kind_id IS NULL THEN tr.kind_id ELSE c.kind_id END,
            COALESCE(c.event_id, tr.event_id),
            is_history(c), tr.under_history OR tr.history
        FROM todos c JOIN tree tr ON c.parent_id = tr.id
        WHERE c.user_id = todo_rows.owner
    )
    SELECT t.id, t.title, t.done, t.done_on, t.due, t."position",
        t.place_id, p.name::text, t.kind_id, k.name::text, t.parent_id, pt.title,
        tr.due, tr.place_id, tr.kind_id,
        pp.name::text, pk.name::text,
        t.repeat_every, t.repeat_unit, t.repeat_from, t.series_id,
        (SELECT string_agg(g.name::text, ' ' ORDER BY tt.tag_id) FROM todo_tags tt JOIN tags g ON g.id = tt.tag_id
         WHERE tt.todo_id = t.id),
        tr.under_history, NOT tr.history AND NOT tr.under_history, tr.list_path, t.user_id, t.stage,
        t.event_id, tr.event_id, e.title, pe.title,
        tr.depth, tr.lineage
    FROM tree tr
        JOIN todos t ON t.id = tr.id
        LEFT JOIN places p ON p.id = t.place_id AND p.user_id = t.user_id
        LEFT JOIN kinds k ON k.id = t.kind_id AND k.user_id = t.user_id
        LEFT JOIN todos pt ON pt.id = t.parent_id AND pt.user_id = t.user_id
        LEFT JOIN tree ptr ON ptr.id = t.parent_id
        LEFT JOIN places pp ON pp.id = ptr.place_id AND pp.user_id = t.user_id
        LEFT JOIN kinds pk ON pk.id = ptr.kind_id AND pk.user_id = t.user_id
        LEFT JOIN events e ON e.id = tr.event_id AND e.user_id = t.user_id
        LEFT JOIN events pe ON pe.id = ptr.event_id AND pe.user_id = t.user_id;
END;
