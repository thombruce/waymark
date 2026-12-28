-- When a todo is due: an ISO date (YYYY-MM-DD), or NULL for none.
ALTER TABLE todos ADD COLUMN due TEXT;
