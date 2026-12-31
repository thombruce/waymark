-- Kinds of place (a supermarket, a bakery): a todo at a kind is at every
-- place of it. Names unique per account ignoring case.
CREATE TABLE kinds (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id BIGINT NOT NULL REFERENCES users ON DELETE CASCADE,
    CONSTRAINT kinds_owned UNIQUE (id, user_id)
);
CREATE UNIQUE INDEX kinds_name ON kinds (user_id, name);
