-- Each todo's tags.
CREATE TABLE todo_tags (
    todo_id BIGINT NOT NULL REFERENCES todos (id) ON DELETE CASCADE,
    tag_id BIGINT NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (todo_id, tag_id)
);
CREATE INDEX todo_tags_tag ON todo_tags (tag_id);
