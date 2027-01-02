-- An event's amount: minor units of its account's currency, signed (in
-- positive, a salary; out negative, a concert), NULL for none; each of a
-- repeating event's occurrences has it. No function uses `events`' row
-- type, so no drop and remake here.
ALTER TABLE events ADD COLUMN amount BIGINT;
