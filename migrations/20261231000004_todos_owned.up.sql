-- Each account's todos (requires the table empty). A todo's place, kind
-- and parent are its own account's: deleting a place or kind clears only
-- that column (Postgres 15's SET NULL (column)), never the owner.
ALTER TABLE todos ADD COLUMN user_id BIGINT NOT NULL REFERENCES users (id) ON DELETE CASCADE;
ALTER TABLE todos ADD CONSTRAINT todos_owned UNIQUE (id, user_id);
ALTER TABLE todos
    DROP CONSTRAINT todos_place_id_fkey,
    DROP CONSTRAINT todos_kind_id_fkey,
    DROP CONSTRAINT todos_parent_id_fkey,
    ADD FOREIGN KEY (place_id, user_id) REFERENCES places (id, user_id) ON DELETE SET NULL (place_id),
    ADD FOREIGN KEY (kind_id, user_id) REFERENCES kinds (id, user_id) ON DELETE SET NULL (kind_id),
    ADD FOREIGN KEY (parent_id, user_id) REFERENCES todos (id, user_id) ON DELETE CASCADE;
CREATE INDEX todos_user ON todos (user_id);
