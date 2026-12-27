-- Ids name todos over SSH (`x 17`), so one must never be reused: without
-- AUTOINCREMENT, deleting the newest todo frees its id for the next one, and
-- a screen left open could act on a todo it never showed. SQLite can't add
-- AUTOINCREMENT to a table, so rebuild it, keeping every id.
CREATE TABLE todos_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    done INTEGER NOT NULL DEFAULT 0,
    -- Order in the list, ascending; new todos go to the end.
    position INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
INSERT INTO todos_new (id, title, done, position, created_at)
    SELECT id, title, done, position, created_at FROM todos;
DROP TABLE todos;
ALTER TABLE todos_new RENAME TO todos;
