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
