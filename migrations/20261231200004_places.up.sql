-- Named places (Home, Tesco Kendal), each account's own: names unique per
-- account ignoring case, an optional address, and where it is once located
-- (lat/lon, from the address). `UNIQUE (id, user_id)`: what the account's
-- other rows point at (composite foreign keys), so a row can only point at
-- its own account's.
CREATE TABLE places (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    address TEXT,
    lat DOUBLE PRECISION,
    lon DOUBLE PRECISION,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id BIGINT NOT NULL REFERENCES users ON DELETE CASCADE,
    CONSTRAINT places_owned UNIQUE (id, user_id)
);
CREATE UNIQUE INDEX places_name ON places (user_id, name);
