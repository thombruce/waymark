ALTER TABLE tags DROP CONSTRAINT tags_owned;
DROP INDEX tags_name;
CREATE UNIQUE INDEX tags_name ON tags (name);
ALTER TABLE tags DROP COLUMN user_id;
