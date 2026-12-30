-- Each saved view's tags (any of them).
CREATE TABLE view_tags (
    view_id BIGINT NOT NULL REFERENCES views (id) ON DELETE CASCADE,
    tag_id BIGINT NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (view_id, tag_id)
);
