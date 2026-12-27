-- What is made from files: thumbnails (on disk in CACHE_DIR), searchable text and picture details. All of it can be
-- made again. A row is stale when its mtime_ns and size differ from the node's.
CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;

CREATE TABLE derived (
    node_id      uuid PRIMARY KEY REFERENCES nodes(id) ON DELETE CASCADE,
    mtime_ns     bigint NOT NULL,
    size         bigint NOT NULL,
    thumb        smallint NOT NULL,        -- 0 to do, 1 done, 2 none
    text_state   smallint NOT NULL,        -- same
    thumb_tries  smallint NOT NULL DEFAULT 0,
    text_tries   smallint NOT NULL DEFAULT 0,
    wanted       timestamptz,              -- someone is looking: do this one next
    body         text,
    ocr          boolean NOT NULL DEFAULT false,
    taken        timestamp,                -- when a photo or video was made, in the camera's local time
    width        integer,
    height       integer
);
CREATE INDEX derived_thumb_todo ON derived (wanted) WHERE thumb = 0;
CREATE INDEX derived_text_todo ON derived (wanted) WHERE text_state = 0;
CREATE INDEX derived_body_idx ON derived USING gin (body public.gin_trgm_ops);
CREATE INDEX nodes_name_trgm ON nodes USING gin (name public.gin_trgm_ops);
