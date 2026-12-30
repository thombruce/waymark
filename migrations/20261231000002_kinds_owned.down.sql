ALTER TABLE kinds DROP CONSTRAINT kinds_owned;
DROP INDEX kinds_name;
CREATE UNIQUE INDEX kinds_name ON kinds (name);
ALTER TABLE kinds DROP COLUMN user_id;
