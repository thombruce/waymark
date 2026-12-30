-- Todos as the app reads them: each with its place's and kind's names, its
-- parent's title, place and kind, and what a sub-task takes from its parent
-- (its date, and its place or kind unless it has either of its own); its
-- own tags; whether it's a sub-task of history (`under_history`), and
-- `current`, neither history nor that; and `list_position`, its parent's
-- position or its own, which with `parent_id IS NOT NULL`, `position` and
-- `id` is the list's order.
CREATE VIEW todo_rows AS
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
    COALESCE(pt.position, t.position) AS list_position
FROM todos t
    LEFT JOIN places p ON p.id = t.place_id
    LEFT JOIN kinds k ON k.id = t.kind_id
    LEFT JOIN todos pt ON pt.id = t.parent_id
    LEFT JOIN places pp ON pp.id = pt.place_id
    LEFT JOIN kinds pk ON pk.id = pt.kind_id;
