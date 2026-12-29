-- citext stays installed: other schemas in the database (the tests') may
-- use it, and up.sql's CREATE EXTENSION IF NOT EXISTS takes it as it is.
DROP TABLE view_tags, views, todo_tags, tags, todos, place_kinds, kinds, places;
