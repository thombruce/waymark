-- A view's tags (a todo shows if it has any of them), both ends the
-- account's own; deleting either end removes the link.
CREATE TABLE view_tags (
    view_id BIGINT NOT NULL,
    tag_id BIGINT NOT NULL,
    user_id BIGINT NOT NULL,
    PRIMARY KEY (view_id, tag_id),
    FOREIGN KEY (view_id, user_id) REFERENCES views (id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (tag_id, user_id) REFERENCES tags (id, user_id) ON DELETE CASCADE
);
