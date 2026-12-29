-- Waymark's schema as of the move to Postgres: SQLite's 0001-0010 in one.
-- From here on, migrations go forward only once deployed; a down.sql is
-- for redoing an unmerged migration locally.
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

-- Kinds of place ("supermarket"): a place can be several.
CREATE TABLE kinds (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX kinds_name ON kinds (name);

CREATE TABLE place_kinds (
    place_id BIGINT NOT NULL REFERENCES places (id) ON DELETE CASCADE,
    kind_id BIGINT NOT NULL REFERENCES kinds (id) ON DELETE CASCADE,
    PRIMARY KEY (place_id, kind_id)
);
CREATE INDEX place_kinds_kind ON place_kinds (kind_id);

CREATE TABLE todos (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    title TEXT NOT NULL,
    done BOOLEAN NOT NULL DEFAULT false,
    -- Ranks siblings: the list's todos, or one todo's sub-tasks.
    position BIGINT NOT NULL,
    due DATE,
    -- At a place, a kind of place (any place of it), or neither; never both.
    place_id BIGINT REFERENCES places (id) ON DELETE SET NULL,
    kind_id BIGINT REFERENCES kinds (id) ON DELETE SET NULL,
    -- A sub-task's todo (one level); deleting a todo deletes its sub-tasks.
    parent_id BIGINT REFERENCES todos (id) ON DELETE CASCADE,
    -- Repeating: all three or none.
    repeat_every BIGINT CHECK (repeat_every BETWEEN 1 AND 999),
    repeat_unit TEXT CHECK (repeat_unit IN ('day', 'week', 'month', 'year')),
    repeat_from TEXT CHECK (repeat_from IN ('due', 'done')),
    -- The first copy's id, shared by a repeating todo's copies (no foreign
    -- key: the first copy can be deleted).
    series_id BIGINT,
    -- The day it was ticked; NULL while open.
    done_on DATE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (kind_id IS NULL OR place_id IS NULL),
    CHECK ((repeat_from IS NULL) = (repeat_every IS NULL)
        AND (repeat_from IS NULL) = (repeat_unit IS NULL))
);
CREATE INDEX todos_parent ON todos (parent_id);
CREATE INDEX todos_series ON todos (series_id);

CREATE TABLE tags (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX tags_name ON tags (name);

CREATE TABLE todo_tags (
    todo_id BIGINT NOT NULL REFERENCES todos (id) ON DELETE CASCADE,
    tag_id BIGINT NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (todo_id, tag_id)
);
CREATE INDEX todo_tags_tag ON todo_tags (tag_id);

-- Saved views: tags (any of), when due, and how done ones show.
CREATE TABLE views (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name CITEXT NOT NULL,
    due TEXT NOT NULL DEFAULT 'any' CHECK (due IN ('any', 'soon', 'week', 'undated')),
    done TEXT NOT NULL DEFAULT 'sink' CHECK (done IN ('sink', 'hide')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX views_name ON views (name);

CREATE TABLE view_tags (
    view_id BIGINT NOT NULL REFERENCES views (id) ON DELETE CASCADE,
    tag_id BIGINT NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (view_id, tag_id)
);
