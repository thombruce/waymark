-- citext stays installed: other schemas in the database (the tests') may
-- use it, and the up migration's CREATE EXTENSION IF NOT EXISTS takes it as
-- it is.
DROP VIEW todo_rows;
DROP FUNCTION is_history(todos);
DROP TABLE view_tags, views, todo_tags, tags, todos, place_kinds, kinds, places;
