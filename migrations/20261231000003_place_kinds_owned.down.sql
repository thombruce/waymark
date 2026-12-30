ALTER TABLE place_kinds
    DROP CONSTRAINT place_kinds_place_id_user_id_fkey,
    DROP CONSTRAINT place_kinds_kind_id_user_id_fkey,
    ADD FOREIGN KEY (place_id) REFERENCES places (id) ON DELETE CASCADE,
    ADD FOREIGN KEY (kind_id) REFERENCES kinds (id) ON DELETE CASCADE;
ALTER TABLE place_kinds DROP COLUMN user_id;
