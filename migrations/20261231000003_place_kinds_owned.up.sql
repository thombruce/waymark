-- A place and a kind of the same account only (requires the table empty).
ALTER TABLE place_kinds ADD COLUMN user_id BIGINT NOT NULL;
ALTER TABLE place_kinds
    DROP CONSTRAINT place_kinds_place_id_fkey,
    DROP CONSTRAINT place_kinds_kind_id_fkey,
    ADD FOREIGN KEY (place_id, user_id) REFERENCES places (id, user_id) ON DELETE CASCADE,
    ADD FOREIGN KEY (kind_id, user_id) REFERENCES kinds (id, user_id) ON DELETE CASCADE;
