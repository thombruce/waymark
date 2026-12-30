-- A todo and a tag of the same account only (requires the table empty).
ALTER TABLE todo_tags ADD COLUMN user_id BIGINT NOT NULL;
ALTER TABLE todo_tags
    DROP CONSTRAINT todo_tags_todo_id_fkey,
    DROP CONSTRAINT todo_tags_tag_id_fkey,
    ADD FOREIGN KEY (todo_id, user_id) REFERENCES todos (id, user_id) ON DELETE CASCADE,
    ADD FOREIGN KEY (tag_id, user_id) REFERENCES tags (id, user_id) ON DELETE CASCADE;
