-- A tag is now something of its own: it has a colour, and it stays when no file carries it.
CREATE TABLE labels (
    user_id  uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name     text NOT NULL,
    color    text NOT NULL DEFAULT 'grey',
    PRIMARY KEY (user_id, name)
);
INSERT INTO labels (user_id, name) SELECT DISTINCT user_id, tag FROM tags;
ALTER TABLE tags ADD FOREIGN KEY (user_id, tag) REFERENCES labels (user_id, name) ON UPDATE CASCADE ON DELETE CASCADE;
CREATE INDEX tags_by_name ON tags (user_id, tag);
