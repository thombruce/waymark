-- Saved views: a name, a filter (tags, any of; when it's due) and how done
-- todos show. Names unique ignoring case (an index, as elsewhere).
CREATE TABLE views (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    -- any; soon: due today or overdue; week: due within 7 days (or
    -- overdue); undated.
    due TEXT NOT NULL DEFAULT 'any' CHECK (due IN ('any', 'soon', 'week', 'undated')),
    -- sink: done ones last; hide: not shown.
    done TEXT NOT NULL DEFAULT 'sink' CHECK (done IN ('sink', 'hide')),
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE UNIQUE INDEX views_name ON views (name COLLATE NOCASE);

-- A view's tags: a todo with any of them (or its todo's) is in it; none,
-- every todo.
CREATE TABLE view_tags (
    view_id INTEGER NOT NULL REFERENCES views(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (view_id, tag_id)
);
