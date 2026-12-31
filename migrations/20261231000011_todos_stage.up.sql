-- The steps before done, for the board: to do, or in progress. Done is its
-- own column (`done`), the special state where ticking's rules apply, so a
-- stage is never "done"; a done todo keeps the stage it had, to go back to
-- if it's unticked. A fixed CHECK to start; a table of each account's own
-- stages when they're user-defined.
ALTER TABLE todos ADD COLUMN stage TEXT NOT NULL DEFAULT 'todo'
    CHECK (stage IN ('todo', 'doing'));
