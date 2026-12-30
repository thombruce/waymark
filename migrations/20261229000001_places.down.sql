DROP TABLE places;
-- citext stays installed: other schemas in the database (the tests') may
-- use it, and CREATE EXTENSION IF NOT EXISTS takes it as it is.
