DROP FUNCTION is_history(todos);
ALTER TABLE todos DROP COLUMN event_id;
CREATE FUNCTION is_history(t todos) RETURNS boolean
LANGUAGE sql STABLE
BEGIN ATOMIC
    SELECT t.done AND t.series_id IS NOT NULL
        AND EXISTS (SELECT 1 FROM todos n WHERE n.series_id = t.series_id AND n.id > t.id);
END;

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
    COALESCE(pt.position, t.position) AS list_position,
    t.user_id,
    t.stage
FROM todos t
    LEFT JOIN places p ON p.id = t.place_id AND p.user_id = t.user_id
    LEFT JOIN kinds k ON k.id = t.kind_id AND k.user_id = t.user_id
    LEFT JOIN todos pt ON pt.id = t.parent_id AND pt.user_id = t.user_id
    LEFT JOIN places pp ON pp.id = pt.place_id AND pp.user_id = t.user_id
    LEFT JOIN kinds pk ON pk.id = pt.kind_id AND pk.user_id = t.user_id;
