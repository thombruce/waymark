ALTER TABLE todo_tags
    DROP CONSTRAINT todo_tags_todo_id_user_id_fkey,
    DROP CONSTRAINT todo_tags_tag_id_user_id_fkey,
    ADD FOREIGN KEY (todo_id) REFERENCES todos (id) ON DELETE CASCADE,
    ADD FOREIGN KEY (tag_id) REFERENCES tags (id) ON DELETE CASCADE;
ALTER TABLE todo_tags DROP COLUMN user_id;
