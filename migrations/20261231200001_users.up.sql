-- Accounts. Sign-up is closed: `waymark add-user` makes one, and
-- `waymark set-password` changes a password (there's no reset by email).
-- Names ignore case (citext), unique through an index. `password_hash` is
-- argon2 (password-auth), never the password.
CREATE EXTENSION IF NOT EXISTS citext;
CREATE TABLE users (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    username CITEXT NOT NULL,
    password_hash TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_username ON users (username);
