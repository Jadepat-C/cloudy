ALTER TABLE users ADD COLUMN email text;
ALTER TABLE users ADD COLUMN notify_email boolean NOT NULL DEFAULT true;

-- what happened to a file or folder. The actor's name is kept as it was.
CREATE TABLE activity (
    id       uuid PRIMARY KEY,
    node_id  uuid NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    actor    text NOT NULL,
    action   text NOT NULL,
    detail   text NOT NULL DEFAULT '',
    at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX activity_node ON activity (node_id, at DESC);

CREATE TABLE notifications (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind        text NOT NULL,
    actor       text NOT NULL,
    node_id     uuid NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    created_at  timestamptz NOT NULL DEFAULT now(),
    read_at     timestamptz
);
-- repeats of the same news stay one unread line
CREATE UNIQUE INDEX notifications_unread ON notifications (user_id, node_id, kind) WHERE read_at IS NULL;

-- one per open editing session: everyone editing a file shares its key
CREATE TABLE office_sessions (
    key         text PRIMARY KEY,
    node_id     uuid NOT NULL,
    path        text NOT NULL,
    -- the file as it was at opening or at the last save; anything else means it changed elsewhere
    mtime_ns    bigint NOT NULL,
    size        bigint NOT NULL,
    versioned   boolean NOT NULL DEFAULT false,
    editors     uuid[] NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
