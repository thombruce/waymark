ALTER TABLE view_tags
    DROP CONSTRAINT view_tags_view_id_user_id_fkey,
    DROP CONSTRAINT view_tags_tag_id_user_id_fkey,
    ADD FOREIGN KEY (view_id) REFERENCES views (id) ON DELETE CASCADE,
    ADD FOREIGN KEY (tag_id) REFERENCES tags (id) ON DELETE CASCADE;
ALTER TABLE view_tags DROP COLUMN user_id;
