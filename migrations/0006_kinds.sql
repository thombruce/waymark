-- Kinds of place ("supermarket", "chemist"): a place can be several, and a
-- todo can be at a kind (any place of it) instead of one place.
CREATE TABLE kinds (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- One kind per name, ignoring case (an index, as for places, so it can be
-- scoped per account later without a rebuild).
CREATE UNIQUE INDEX kinds_name ON kinds (name COLLATE NOCASE);

CREATE TABLE place_kinds (
    place_id INTEGER NOT NULL REFERENCES places(id) ON DELETE CASCADE,
    kind_id INTEGER NOT NULL REFERENCES kinds(id) ON DELETE CASCADE,
    PRIMARY KEY (place_id, kind_id)
);

-- At a kind: a todo has a place or a kind, never both (the CHECK), or
-- neither. A kind deleted leaves its todos without one.
ALTER TABLE todos ADD COLUMN kind_id INTEGER REFERENCES kinds(id) ON DELETE SET NULL
    CHECK (kind_id IS NULL OR place_id IS NULL);
