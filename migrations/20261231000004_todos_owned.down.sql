DROP INDEX todos_user;
ALTER TABLE todos
    DROP CONSTRAINT todos_place_id_user_id_fkey,
    DROP CONSTRAINT todos_kind_id_user_id_fkey,
    DROP CONSTRAINT todos_parent_id_user_id_fkey,
    ADD FOREIGN KEY (place_id) REFERENCES places (id) ON DELETE SET NULL,
    ADD FOREIGN KEY (kind_id) REFERENCES kinds (id) ON DELETE SET NULL,
    ADD FOREIGN KEY (parent_id) REFERENCES todos (id) ON DELETE CASCADE;
ALTER TABLE todos DROP CONSTRAINT todos_owned;
ALTER TABLE todos DROP COLUMN user_id;
