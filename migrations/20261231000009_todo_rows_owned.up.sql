-- The todo's account, for every query on the view to filter by (added at
-- the end, as CREATE OR REPLACE VIEW can only add columns there). Each
-- join is to the same account's rows too: the foreign keys make that so
-- anyway, but it lets a filter on `user_id` reach the joined tables, so a
-- list doesn't scan every account's todos for its parents.
CREATE OR REPLACE VIEW todo_rows AS
SELECT t.id, t.title, t.done, t.done_on, t.due, t.position,
    t.place_id, p.name::text AS place, t.kind_id, k.name::text AS kind,
    t.parent_id, pt.title AS parent,
    COALESCE(t.due, pt.due) AS effective_due,
    CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.place_id
        ELSE t.place_id END AS effective_place_id,
    CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.kind_id
        ELSE t.kind_id END AS effective_kind_id,
    pp.name::text AS parent_place, pk.name::text AS parent_kind,
    t.repeat_every, t.repeat_unit, t.repeat_from, t.series_id,
    (SELECT string_agg(g.name::text, ' ' ORDER BY tt.tag_id) FROM todo_tags tt JOIN tags g ON g.id = tt.tag_id
     WHERE tt.todo_id = t.id) AS tags,
    pt.id IS NOT NULL AND is_history(pt) AS under_history,
    NOT is_history(t) AND NOT (pt.id IS NOT NULL AND is_history(pt)) AS current,
    COALESCE(pt.position, t.position) AS list_position,
    t.user_id
FROM todos t
    LEFT JOIN places p ON p.id = t.place_id AND p.user_id = t.user_id
    LEFT JOIN kinds k ON k.id = t.kind_id AND k.user_id = t.user_id
    LEFT JOIN todos pt ON pt.id = t.parent_id AND pt.user_id = t.user_id
    LEFT JOIN places pp ON pp.id = pt.place_id AND pp.user_id = t.user_id
    LEFT JOIN kinds pk ON pk.id = pt.kind_id AND pk.user_id = t.user_id;
