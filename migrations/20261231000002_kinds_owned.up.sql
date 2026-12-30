-- Each account's kinds of place, as places (requires the table empty).
ALTER TABLE kinds ADD COLUMN user_id BIGINT NOT NULL REFERENCES users (id) ON DELETE CASCADE;
DROP INDEX kinds_name;
CREATE UNIQUE INDEX kinds_name ON kinds (user_id, name);
ALTER TABLE kinds ADD CONSTRAINT kinds_owned UNIQUE (id, user_id);
