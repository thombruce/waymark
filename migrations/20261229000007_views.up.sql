-- Saved views: tags (any of), when due, and how done ones show.
CREATE TABLE views (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    due TEXT NOT NULL DEFAULT 'any' CHECK (due IN ('any', 'soon', 'week', 'undated')),
    done TEXT NOT NULL DEFAULT 'sink' CHECK (done IN ('sink', 'hide')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX views_name ON views (name);
