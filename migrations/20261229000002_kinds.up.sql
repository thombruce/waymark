-- Kinds of place ("supermarket"): a place can be several.
CREATE TABLE kinds (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX kinds_name ON kinds (name);
