-- Sub-tasks: a todo under another, one level deep (the app refuses a parent
-- that has a parent). Deleting a parent deletes its sub-tasks. A sub-task's
-- own due date and place are NULL to use its parent's.
ALTER TABLE todos ADD COLUMN parent_id INTEGER REFERENCES todos(id) ON DELETE CASCADE;

CREATE INDEX todos_parent ON todos (parent_id);
