-- The old `due` skipped: `skip` rows go back to it.
UPDATE todos SET repeat_from = 'due' WHERE repeat_from = 'skip';
ALTER TABLE todos
    DROP CONSTRAINT todos_repeat_from_check,
    ADD CONSTRAINT todos_repeat_from_check
        CHECK (repeat_from IN ('due', 'done'));
