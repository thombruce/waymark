-- Events: places in time. Things happen at them (a birthday, Christmas, a
-- ski trip); they aren't completed, ranked or worked through, so they're
-- their own model, not a kind of todo. All-day: a day, or a span of days
-- (`ends`, from `starts` on). A repeat rule, counted from `starts`, all or
-- none (as todos', without "after done"); a repeating event isn't copied:
-- its occurrences are worked out. Optionally at a place, the account's own
-- (a deleted place clears just that). Titles needn't be unique: two
-- "Birthday"s are fine.
CREATE TABLE events (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users ON DELETE CASCADE,
    title TEXT NOT NULL,
    starts DATE NOT NULL,
    ends DATE CHECK (ends >= starts),
    repeat_every INTEGER CHECK (repeat_every BETWEEN 1 AND 999),
    repeat_unit TEXT CHECK (repeat_unit IN ('day', 'week', 'month', 'year')),
    place_id BIGINT,
    CHECK ((repeat_every IS NULL) = (repeat_unit IS NULL)),
    -- For todos to link to one of the account's own events (next).
    CONSTRAINT events_owned UNIQUE (id, user_id),
    FOREIGN KEY (place_id, user_id) REFERENCES places (id, user_id) ON DELETE SET NULL (place_id)
);
CREATE INDEX events_user ON events (user_id, starts);
