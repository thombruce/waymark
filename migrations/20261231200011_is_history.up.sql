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
