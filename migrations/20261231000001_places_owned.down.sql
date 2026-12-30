ALTER TABLE places DROP CONSTRAINT places_owned;
DROP INDEX places_name;
CREATE UNIQUE INDEX places_name ON places (name);
ALTER TABLE places DROP COLUMN user_id;
