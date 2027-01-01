-- Where a todo is: the places it can be done at (Boots and Tesco), as
-- many as it has, both ends the account's own; deleting either end
-- removes the link. With `todo_kinds`, its "where" (none: its parent's).
CREATE TABLE todo_places (
    todo_id BIGINT NOT NULL,
    place_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    PRIMARY KEY (todo_id, place_id),
    FOREIGN KEY (todo_id, user_id) REFERENCES todos (id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (place_id, user_id) REFERENCES places (id, user_id) ON DELETE CASCADE
);
CREATE INDEX todo_places_place ON todo_places (place_id);
