-- Which kinds each place is (Tesco Kendal: a supermarket), both ends the
-- account's own; deleting either end removes the link.
CREATE TABLE place_kinds (
    place_id BIGINT NOT NULL,
    kind_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    PRIMARY KEY (place_id, kind_id),
    FOREIGN KEY (place_id, user_id) REFERENCES places (id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (kind_id, user_id) REFERENCES kinds (id, user_id) ON DELETE CASCADE
);
CREATE INDEX place_kinds_kind ON place_kinds (kind_id);
