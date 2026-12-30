-- Each account's saved views, as places (requires the table empty).
ALTER TABLE views ADD COLUMN user_id BIGINT NOT NULL REFERENCES users (id) ON DELETE CASCADE;
DROP INDEX views_name;
CREATE UNIQUE INDEX views_name ON views (user_id, name);
ALTER TABLE views ADD CONSTRAINT views_owned UNIQUE (id, user_id);
