-- `todo_rows(user_id)`, every query's todos: a function of the account,
-- a recursive walk down each of that account's trees (so only its todos),
-- from the top-level todos. Each todo takes its date and its event from
-- the nearest ancestor with one (its own first), and its "where", the
-- places and kinds it can be done at (`todo_places`, `todo_kinds`), from
-- the nearest with any, the whole set; its parent's columns are the
-- parent's effective ones (what "Same as" means). Sets are arrays, ids by
-- id and names by name, empty for none (never null).
-- History, a repeating todo's done copy, takes its whole subtree with it
-- (`under_history`: any ancestor is history). `depth` is 0 at the top;
-- `list_path` orders a list depth first, each todo after its parent,
-- siblings by position (positions and ids from the top down, so
-- `list_path[2]` is its tree's top todo). `todo_rows.owner`, so a
-- `todos` column of that name could never take its place. Each join also
-- matches `user_id` (the foreign keys make that so anyway): it lets the
-- account's filter reach the joined tables, so a list doesn't scan every
-- account's todos for its parents.
CREATE FUNCTION todo_rows(owner BIGINT) RETURNS TABLE (
    id BIGINT, title TEXT, done BOOLEAN, done_on DATE, due DATE, "position" BIGINT,
    place_ids BIGINT[], places TEXT[], kind_ids BIGINT[], kinds TEXT[],
    parent_id BIGINT, parent TEXT,
    effective_due DATE, effective_place_ids BIGINT[], effective_kind_ids BIGINT[],
    effective_kinds TEXT[], parent_places TEXT[], parent_kinds TEXT[],
    repeat_every BIGINT, repeat_unit TEXT, repeat_from TEXT, series_id BIGINT,
    under_history BOOLEAN, current BOOLEAN, list_path BIGINT[], user_id BIGINT, stage TEXT,
    event_id BIGINT, effective_event_id BIGINT, event TEXT, parent_event TEXT,
    depth INTEGER
)
LANGUAGE sql STABLE
BEGIN ATOMIC
    WITH RECURSIVE tree (id, depth, list_path, due, own_places, own_kinds, place_ids, kind_ids,
                         event_id, history, under_history) AS (
        SELECT t.id, 0, ARRAY[t."position", t.id], t.due, o.places, o.kinds, o.places, o.kinds,
            t.event_id, is_history(t), false
        FROM todos t
            CROSS JOIN LATERAL (SELECT
                ARRAY(SELECT tp.place_id FROM todo_places tp
                      WHERE tp.todo_id = t.id AND tp.user_id = t.user_id ORDER BY tp.place_id) AS places,
                ARRAY(SELECT tk.kind_id FROM todo_kinds tk
                      WHERE tk.todo_id = t.id AND tk.user_id = t.user_id ORDER BY tk.kind_id) AS kinds) o
        WHERE t.user_id = todo_rows.owner AND t.parent_id IS NULL
        UNION ALL
        SELECT c.id, tr.depth + 1, tr.list_path || ARRAY[c."position", c.id],
            COALESCE(c.due, tr.due), o.places, o.kinds,
            CASE WHEN cardinality(o.places) = 0 AND cardinality(o.kinds) = 0 THEN tr.place_ids ELSE o.places END,
            CASE WHEN cardinality(o.places) = 0 AND cardinality(o.kinds) = 0 THEN tr.kind_ids ELSE o.kinds END,
            COALESCE(c.event_id, tr.event_id),
            is_history(c), tr.under_history OR tr.history
        FROM todos c JOIN tree tr ON c.parent_id = tr.id
            CROSS JOIN LATERAL (SELECT
                ARRAY(SELECT tp.place_id FROM todo_places tp
                      WHERE tp.todo_id = c.id AND tp.user_id = c.user_id ORDER BY tp.place_id) AS places,
                ARRAY(SELECT tk.kind_id FROM todo_kinds tk
                      WHERE tk.todo_id = c.id AND tk.user_id = c.user_id ORDER BY tk.kind_id) AS kinds) o
        WHERE c.user_id = todo_rows.owner
    )
    SELECT t.id, t.title, t.done, t.done_on, t.due, t."position",
        tr.own_places,
        ARRAY(SELECT p.name::text FROM places p
              WHERE p.id = ANY(tr.own_places) AND p.user_id = t.user_id ORDER BY p.name),
        tr.own_kinds,
        ARRAY(SELECT k.name::text FROM kinds k
              WHERE k.id = ANY(tr.own_kinds) AND k.user_id = t.user_id ORDER BY k.name),
        t.parent_id, pt.title,
        tr.due, tr.place_ids, tr.kind_ids,
        ARRAY(SELECT k.name::text FROM kinds k
              WHERE k.id = ANY(tr.kind_ids) AND k.user_id = t.user_id ORDER BY k.name),
        ARRAY(SELECT p.name::text FROM places p
              WHERE p.id = ANY(ptr.place_ids) AND p.user_id = t.user_id ORDER BY p.name),
        ARRAY(SELECT k.name::text FROM kinds k
              WHERE k.id = ANY(ptr.kind_ids) AND k.user_id = t.user_id ORDER BY k.name),
        t.repeat_every, t.repeat_unit, t.repeat_from, t.series_id,
        tr.under_history, NOT tr.history AND NOT tr.under_history, tr.list_path, t.user_id, t.stage,
        t.event_id, tr.event_id, e.title, pe.title,
        tr.depth
    FROM tree tr
        JOIN todos t ON t.id = tr.id
        LEFT JOIN todos pt ON pt.id = t.parent_id AND pt.user_id = t.user_id
        LEFT JOIN tree ptr ON ptr.id = t.parent_id
        LEFT JOIN events e ON e.id = tr.event_id AND e.user_id = t.user_id
        LEFT JOIN events pe ON pe.id = ptr.event_id AND pe.user_id = t.user_id;
END;
