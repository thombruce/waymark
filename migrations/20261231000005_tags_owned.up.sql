-- Each account's tags, as places (requires the table empty).
ALTER TABLE tags ADD COLUMN user_id BIGINT NOT NULL REFERENCES users (id) ON DELETE CASCADE;
DROP INDEX tags_name;
CREATE UNIQUE INDEX tags_name ON tags (user_id, name);
ALTER TABLE tags ADD CONSTRAINT tags_owned UNIQUE (id, user_id);
