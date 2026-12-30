-- Which kinds each place is.
CREATE TABLE place_kinds (
    place_id BIGINT NOT NULL REFERENCES places (id) ON DELETE CASCADE,
    kind_id BIGINT NOT NULL REFERENCES kinds (id) ON DELETE CASCADE,
    PRIMARY KEY (place_id, kind_id)
);
CREATE INDEX place_kinds_kind ON place_kinds (kind_id);
