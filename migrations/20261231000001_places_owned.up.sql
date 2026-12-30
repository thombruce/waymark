-- Each account's places. Requires the table empty (nothing deployed yet):
-- a column that can't be NULL, with no value to give rows already there.
-- Names are unique per account; (id, user_id) is what the tables that
-- point at a place reference, so they can only point at their own
-- account's.
ALTER TABLE places ADD COLUMN user_id BIGINT NOT NULL REFERENCES users (id) ON DELETE CASCADE;
DROP INDEX places_name;
CREATE UNIQUE INDEX places_name ON places (user_id, name);
ALTER TABLE places ADD CONSTRAINT places_owned UNIQUE (id, user_id);
