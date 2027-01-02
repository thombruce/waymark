-- "Every…, from its date, skipping missed ones": `skip`, today's rolling.
-- `due` now owes each slot (ticked late, the next is the slot after the
-- copy's own date), so existing `due` rows (bills) stop skipping.
ALTER TABLE todos
    DROP CONSTRAINT todos_repeat_from_check,
    ADD CONSTRAINT todos_repeat_from_check
        CHECK (repeat_from IN ('due', 'skip', 'done'));
