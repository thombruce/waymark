ALTER TABLE views DROP CONSTRAINT views_owned;
DROP INDEX views_name;
CREATE UNIQUE INDEX views_name ON views (name);
ALTER TABLE views DROP COLUMN user_id;
