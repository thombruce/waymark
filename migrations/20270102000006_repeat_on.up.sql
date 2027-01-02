-- A monthly or yearly rule on the month's last day, whatever day it
-- started on (`repeat_on = 'last'`: day 31, clamped; a series starting on
-- 30 April then comes on 31 May), for todos and events; NULL keeps its
-- date's day. Text, for "first Monday" and the like later. `todo_rows`
-- and `is_history` use `todos`' row type, so they're dropped first and
-- made again after from `db/functions/`; `todo_rows` gains `repeat_on`.
DROP FUNCTION todo_rows(BIGINT);
DROP FUNCTION is_history(todos);
-- `repeat_unit IS NOT NULL` spelled out: NULL IN (...) is NULL, which a
-- CHECK lets through, so a todo with no rule could keep 'last'.
ALTER TABLE todos ADD COLUMN repeat_on TEXT,
    ADD CONSTRAINT todos_repeat_on_check
        CHECK (repeat_on IS NULL OR (repeat_on = 'last' AND repeat_unit IS NOT NULL
            AND repeat_unit IN ('month', 'year') AND repeat_from <> 'done'));
ALTER TABLE events ADD COLUMN repeat_on TEXT,
    ADD CONSTRAINT events_repeat_on_check
        CHECK (repeat_on IS NULL OR (repeat_on = 'last' AND repeat_unit IS NOT NULL
            AND repeat_unit IN ('month', 'year')));

-- History, defined once: a repeating todo's done copy with a newer one in
-- its series. Its body is bound at creation (`BEGIN ATOMIC`) to this
-- schema's `todos`. Postgres (18.7, CI's; not 18.4) won't alter `todos`
-- while this uses its row type, and neither version drops or retypes a
-- column either function reads: a migration altering `todos` drops this
-- and `todo_rows` first and makes them again after (the safe course, as
-- CI's server is stricter than a local one may be).
-- For one row (the writes' checks). `todo_rows` applies the same rule to
-- every row at once with a join (a call per row was about half its cost);
-- a test keeps the two in step (`todos::tests::history_is_one_rule`).
-- Within the todo's own account, as the join is (a series never leaves
-- one: its id is its first copy's, and every copy is made beside it).
CREATE FUNCTION is_history(t todos) RETURNS boolean
LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT t.done AND t.series_id IS NOT NULL
        AND EXISTS (SELECT 1 FROM todos n
                    WHERE n.series_id = t.series_id AND n.user_id = t.user_id AND n.id > t.id);
END;

-- `todo_rows(user_id)`, every query's todos: a function of the account,
-- a recursive walk down each of that account's trees (so only its todos),
-- from the top-level todos. Each todo takes its date and its event from
-- the nearest ancestor with one (its own first), and its "where", the
-- places and kinds it can be done at (`todo_places`, `todo_kinds`), from
-- the nearest with any, the whole set; its parent's columns are the
-- parent's effective ones (what "Same as" means). Sets are arrays, ids by
-- id and names by name, empty for none (never null). Each account's links
-- are aggregated once (`own_places`, `own_kinds`, ids and names) and
-- joined into the walk, names carried down with ids: no query per row,
-- which had been nearly all of the cost; history likewise (`newest`).
-- Roughly 4x faster for it (5,038 todos: a full list 130ms to 36ms, one
-- todo 66ms to 23ms, JIT off). The planner's estimate of a recursive
-- walk's rows depends on the data and can be off by orders of magnitude,
-- enough to trip JIT where compiling costs far more than the query, so
-- the pool runs with JIT off (`db::connect_with`).
-- ponytail: `newest` reads every account's series rows through
-- `todos_series` (0.05ms here), and `own_places`/`own_kinds` every
-- account's links (no `user_id` index on either; a few ms at 40
-- accounts): a `(user_id, series_id)` index on `todos` and `user_id`
-- indexes on the link tables when there are many accounts.
-- History, a repeating todo's done copy, takes its whole subtree with it
-- (`under_history`: any ancestor is history). `depth` is 0 at the top;
-- `list_path` orders a list depth first, each todo after its parent,
-- siblings by position (positions and ids from the top down, so
-- `list_path[2]` is its tree's top todo). `todo_rows.owner`, so a
-- `todos` column of that name could never take its place. Each join also
-- matches `user_id` (the foreign keys make that so anyway): it lets the
-- account's filter reach the joined tables, so a list doesn't scan every
-- account's todos for its parents.
-- `amount` (minor units, signed: in positive, out negative; none NULL) and
-- the account's `currency`, so a row can say its amount without a second
-- read (20270102000002_todos_amount).
-- `starts` (not before: a todo not meant to be done yet) and
-- `effective_starts`, the latest of its own and its ancestors' (a sub-task
-- can't start before its todo; NULLs ignored) (20270102000005_todos_starts).
-- `repeat_on`: 'last' for months and years on the month's last day, else
-- NULL (20270102000006_repeat_on).
CREATE FUNCTION todo_rows(owner BIGINT) RETURNS TABLE (
    id BIGINT, title TEXT, done BOOLEAN, done_on DATE, due DATE, "position" BIGINT,
    place_ids BIGINT[], places TEXT[], kind_ids BIGINT[], kinds TEXT[],
    parent_id BIGINT, parent TEXT,
    effective_due DATE, effective_place_ids BIGINT[], effective_kind_ids BIGINT[],
    effective_kinds TEXT[], parent_places TEXT[], parent_kinds TEXT[],
    repeat_every BIGINT, repeat_unit TEXT, repeat_from TEXT, series_id BIGINT,
    under_history BOOLEAN, current BOOLEAN, list_path BIGINT[], user_id BIGINT, stage TEXT,
    event_id BIGINT, effective_event_id BIGINT, event TEXT, parent_event TEXT,
    depth INTEGER, amount BIGINT, currency TEXT, starts DATE, effective_starts DATE,
    repeat_on TEXT
)
LANGUAGE sql STABLE
BEGIN ATOMIC
    WITH RECURSIVE
    own_places (todo_id, ids, names) AS (
        SELECT tp.todo_id, array_agg(tp.place_id ORDER BY tp.place_id),
            array_agg(p.name::text ORDER BY p.name)
        FROM todo_places tp JOIN places p ON p.id = tp.place_id AND p.user_id = tp.user_id
        WHERE tp.user_id = todo_rows.owner
        GROUP BY tp.todo_id
    ),
    own_kinds (todo_id, ids, names) AS (
        SELECT tk.todo_id, array_agg(tk.kind_id ORDER BY tk.kind_id),
            array_agg(k.name::text ORDER BY k.name)
        FROM todo_kinds tk JOIN kinds k ON k.id = tk.kind_id AND k.user_id = tk.user_id
        WHERE tk.user_id = todo_rows.owner
        GROUP BY tk.todo_id
    ),
    -- Each series' newest copy: a done copy older than it is history,
    -- `is_history`'s rule, here for every row at once (the function's
    -- `EXISTS` per row was about half of what was left; the two are
    -- tested to agree, `todos::tests::history_is_one_rule`). The walk's
    -- copy of it, for a sub-task, can't matter today (no write puts one in
    -- a series) but keeps the rule the same at every level.
    newest (series_id, id) AS (
        SELECT n.series_id, max(n.id) FROM todos n
        WHERE n.user_id = todo_rows.owner AND n.series_id IS NOT NULL
        GROUP BY n.series_id
    ),
    -- Its own set (ids and names), then its effective one: its own, else
    -- (none of either) its parent's.
    tree (id, depth, list_path, due, starts, own_place_ids, own_place_names, own_kind_ids, own_kind_names,
          place_ids, place_names, kind_ids, kind_names, event_id, history, under_history) AS (
        SELECT t.id, 0, ARRAY[t."position", t.id], t.due, t.starts,
            COALESCE(op.ids, '{}'), COALESCE(op.names, '{}'),
            COALESCE(ok.ids, '{}'), COALESCE(ok.names, '{}'),
            COALESCE(op.ids, '{}'), COALESCE(op.names, '{}'),
            COALESCE(ok.ids, '{}'), COALESCE(ok.names, '{}'),
            t.event_id, COALESCE(t.done AND nw.id > t.id, false), false
        FROM todos t
            LEFT JOIN newest nw ON nw.series_id = t.series_id
            LEFT JOIN own_places op ON op.todo_id = t.id
            LEFT JOIN own_kinds ok ON ok.todo_id = t.id
        WHERE t.user_id = todo_rows.owner AND t.parent_id IS NULL
        UNION ALL
        SELECT c.id, tr.depth + 1, tr.list_path || ARRAY[c."position", c.id],
            COALESCE(c.due, tr.due), GREATEST(c.starts, tr.starts),
            COALESCE(op.ids, '{}'), COALESCE(op.names, '{}'),
            COALESCE(ok.ids, '{}'), COALESCE(ok.names, '{}'),
            CASE WHEN op.ids IS NULL AND ok.ids IS NULL THEN tr.place_ids ELSE COALESCE(op.ids, '{}') END,
            CASE WHEN op.ids IS NULL AND ok.ids IS NULL THEN tr.place_names ELSE COALESCE(op.names, '{}') END,
            CASE WHEN op.ids IS NULL AND ok.ids IS NULL THEN tr.kind_ids ELSE COALESCE(ok.ids, '{}') END,
            CASE WHEN op.ids IS NULL AND ok.ids IS NULL THEN tr.kind_names ELSE COALESCE(ok.names, '{}') END,
            COALESCE(c.event_id, tr.event_id),
            COALESCE(c.done AND nw.id > c.id, false), tr.under_history OR tr.history
        FROM todos c JOIN tree tr ON c.parent_id = tr.id
            LEFT JOIN newest nw ON nw.series_id = c.series_id
            LEFT JOIN own_places op ON op.todo_id = c.id
            LEFT JOIN own_kinds ok ON ok.todo_id = c.id
        WHERE c.user_id = todo_rows.owner
    )
    SELECT t.id, t.title, t.done, t.done_on, t.due, t."position",
        tr.own_place_ids, tr.own_place_names, tr.own_kind_ids, tr.own_kind_names,
        t.parent_id, pt.title,
        tr.due, tr.place_ids, tr.kind_ids, tr.kind_names,
        COALESCE(ptr.place_names, '{}'), COALESCE(ptr.kind_names, '{}'),
        t.repeat_every, t.repeat_unit, t.repeat_from, t.series_id,
        tr.under_history, NOT tr.history AND NOT tr.under_history, tr.list_path, t.user_id, t.stage,
        t.event_id, tr.event_id, e.title, pe.title,
        tr.depth, t.amount, u.currency, t.starts, tr.starts, t.repeat_on
    FROM tree tr
        JOIN todos t ON t.id = tr.id AND t.user_id = todo_rows.owner
        JOIN users u ON u.id = todo_rows.owner
        LEFT JOIN todos pt ON pt.id = t.parent_id AND pt.user_id = t.user_id
        LEFT JOIN tree ptr ON ptr.id = t.parent_id
        LEFT JOIN events e ON e.id = tr.event_id AND e.user_id = t.user_id
        LEFT JOIN events pe ON pe.id = ptr.event_id AND pe.user_id = t.user_id;
END;
