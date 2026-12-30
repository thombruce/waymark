-- Signed-in sessions, kept by tower-sessions' Postgres store, which reads
-- and writes this table (its own shape) in the database's current schema.
CREATE TABLE sessions (
    id TEXT PRIMARY KEY NOT NULL,
    data BYTEA NOT NULL,
    expiry_date TIMESTAMPTZ NOT NULL
);
-- For the sweep of expired ones.
CREATE INDEX sessions_expiry ON sessions (expiry_date);
