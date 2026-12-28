-- Named places todos can be at ("Home", "Tesco Kendal"). The address is
-- what's geocoded; lat/lon stay NULL until it is (or if it can't be).
CREATE TABLE places (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    address TEXT,
    lat REAL,
    lon REAL,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- Where a todo is; a place deleted leaves its todos placeless.
ALTER TABLE todos ADD COLUMN place_id INTEGER REFERENCES places(id) ON DELETE SET NULL;
