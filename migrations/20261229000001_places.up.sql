-- Waymark's first Postgres migration: SQLite's 0001-0010 became these ten,
-- a table each, then the shared rules (`is_history`, `todo_rows`).
--
-- Names are citext, unique through indexes (not table constraints), so
-- scoping them per account later is a drop-and-create.
CREATE EXTENSION IF NOT EXISTS citext;

CREATE TABLE places (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    address TEXT,
    -- Set by geocoding; NULL until located.
    lat DOUBLE PRECISION,
    lon DOUBLE PRECISION,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX places_name ON places (name);
