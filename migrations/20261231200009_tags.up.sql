-- Tags (`+ski-trip`), names unique per account ignoring case, stored
-- without their `+`.
CREATE TABLE tags (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id BIGINT NOT NULL REFERENCES users ON DELETE CASCADE,
    CONSTRAINT tags_owned UNIQUE (id, user_id)
);
CREATE UNIQUE INDEX tags_name ON tags (user_id, name);
