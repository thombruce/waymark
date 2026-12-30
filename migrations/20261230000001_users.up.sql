-- Accounts. Sign-up is closed: `waymark add-user` makes one, and
-- `waymark set-password` changes a password (there's no reset by email).
-- Names ignore case (citext), unique through an index.
CREATE TABLE users (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    username CITEXT NOT NULL,
    -- argon2 (password-auth), never the password.
    password_hash TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_username ON users (username);
