-- A view and a tag of the same account only (requires the table empty).
ALTER TABLE view_tags ADD COLUMN user_id BIGINT NOT NULL;
ALTER TABLE view_tags
    DROP CONSTRAINT view_tags_view_id_fkey,
    DROP CONSTRAINT view_tags_tag_id_fkey,
    ADD FOREIGN KEY (view_id, user_id) REFERENCES views (id, user_id) ON DELETE CASCADE,
    ADD FOREIGN KEY (tag_id, user_id) REFERENCES tags (id, user_id) ON DELETE CASCADE;
