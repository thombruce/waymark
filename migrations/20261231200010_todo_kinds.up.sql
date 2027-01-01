-- Where a todo is, by kind: any place of each kind (any pharmacy, any
-- supermarket), as many as it has, both ends the account's own; deleting
-- either end removes the link. A kind with no places ("online") is
-- somewhere, just not on the map.
CREATE TABLE todo_kinds (
    todo_id BIGINT NOT NULL,
    kind_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    PRIMARY KEY (todo_id, kind_id),
    FOREIGN KEY (todo_id, user_id) REFERENCES todos (id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (kind_id, user_id) REFERENCES kinds (id, user_id) ON DELETE CASCADE
);
CREATE INDEX todo_kinds_kind ON todo_kinds (kind_id);
