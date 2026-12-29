-- Waymark's schema as of the move to Postgres: SQLite's 0001-0010 in one.
-- From here on, migrations go forward only once deployed; a .down.sql is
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

-- Whether a todo is a repeating todo's history: a done copy with a newer
-- copy in its series (copies' ids grow). The one definition, for every
-- query that leaves history out (as `is_history(t)`).
-- ponytail: not inlined (its EXISTS keeps the planner from it), so it's a
-- call per row: ~15ms for 5,000 todos, against ~3ms inlined. If that ever
-- shows, compute it in the view with a LATERAL join instead.
CREATE FUNCTION is_history(t todos) RETURNS boolean
LANGUAGE sql STABLE AS $$
    SELECT t.done AND t.series_id IS NOT NULL
        AND EXISTS (SELECT 1 FROM todos n WHERE n.series_id = t.series_id AND n.id > t.id)
$$;

-- Todos as the app reads them: each with its place's and kind's names, its
-- parent's title, place and kind, and what a sub-task takes from its parent
-- (its date, and its place or kind unless it has either of its own); its
-- own tags; whether it's history or a sub-task of history (`current` is
-- neither); and `list_position`, its parent's position or its own, which
-- with `parent_id IS NOT NULL`, `position` and `id` is the list's order.
CREATE VIEW todo_rows AS
SELECT t.id, t.title, t.done, t.done_on, t.due, t.position,
    t.place_id, p.name::text AS place, t.kind_id, k.name::text AS kind,
    t.parent_id, pt.title AS parent,
    COALESCE(t.due, pt.due) AS effective_due,
    CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.place_id
        ELSE t.place_id END AS effective_place_id,
    CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.kind_id
        ELSE t.kind_id END AS effective_kind_id,
    pp.name::text AS parent_place, pk.name::text AS parent_kind,
    t.repeat_every, t.repeat_unit, t.repeat_from, t.series_id,
    (SELECT string_agg(g.name::text, ' ') FROM todo_tags tt JOIN tags g ON g.id = tt.tag_id
     WHERE tt.todo_id = t.id) AS tags,
    is_history(t) AS history,
    pt.id IS NOT NULL AND is_history(pt) AS under_history,
    NOT is_history(t) AND NOT (pt.id IS NOT NULL AND is_history(pt)) AS current,
    COALESCE(pt.position, t.position) AS list_position
FROM todos t
    LEFT JOIN places p ON p.id = t.place_id
    LEFT JOIN kinds k ON k.id = t.kind_id
    LEFT JOIN todos pt ON pt.id = t.parent_id
    LEFT JOIN places pp ON pp.id = pt.place_id
    LEFT JOIN kinds pk ON pk.id = pt.kind_id;
