-- Todos, each account's own. Its event and parent are its own account's
-- (composite foreign keys): deleting an event clears only that column
-- (Postgres 15's SET NULL (column)); deleting a todo deletes its
-- sub-tasks, at any depth. Where it is, places and kinds of place, is
-- `todo_places` and `todo_kinds`. A repeat rule (every N units from its due date, or N units
-- after it's done), all or none; `series_id`, its series' first copy's id
-- (no foreign key: the first copy can be deleted), `done_on`, the day it
-- was ticked; a repeating todo's copies keep its event. `position` ranks
-- siblings. `stage`, the board's steps before done (done is `done`
-- itself): a done todo keeps the stage it had, to go back to if it's
-- unticked; a fixed CHECK to start, a table of each account's own stages
-- when they're user-defined.
CREATE TABLE todos (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    title TEXT NOT NULL,
    done BOOLEAN NOT NULL DEFAULT false,
    "position" BIGINT NOT NULL,
    due DATE,
    parent_id BIGINT,
    repeat_every BIGINT CHECK (repeat_every BETWEEN 1 AND 999),
    repeat_unit TEXT CHECK (repeat_unit IN ('day', 'week', 'month', 'year')),
    repeat_from TEXT CHECK (repeat_from IN ('due', 'done')),
    series_id BIGINT,
    done_on DATE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    user_id BIGINT NOT NULL REFERENCES users ON DELETE CASCADE,
    stage TEXT NOT NULL DEFAULT 'todo' CHECK (stage IN ('todo', 'doing')),
    event_id BIGINT,
    CHECK ((repeat_from IS NULL) = (repeat_every IS NULL)
        AND (repeat_from IS NULL) = (repeat_unit IS NULL)),
    CONSTRAINT todos_owned UNIQUE (id, user_id),
    FOREIGN KEY (parent_id, user_id) REFERENCES todos (id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (event_id, user_id) REFERENCES events (id, user_id) ON DELETE SET NULL (event_id)
);
CREATE INDEX todos_user ON todos (user_id);
CREATE INDEX todos_parent ON todos (parent_id);
CREATE INDEX todos_series ON todos (series_id);
CREATE INDEX todos_event ON todos (event_id) WHERE event_id IS NOT NULL;
