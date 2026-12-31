-- Saved views: a filter (their tags, any of: `view_tags`; when they're
-- due) and whether done todos sink or hide. Names unique per account
-- ignoring case.
CREATE TABLE views (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    due TEXT NOT NULL DEFAULT 'any' CHECK (due IN ('any', 'soon', 'week', 'undated')),
    done TEXT NOT NULL DEFAULT 'sink' CHECK (done IN ('sink', 'hide')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id BIGINT NOT NULL REFERENCES users ON DELETE CASCADE,
    CONSTRAINT views_owned UNIQUE (id, user_id)
);
CREATE UNIQUE INDEX views_name ON views (user_id, name);
