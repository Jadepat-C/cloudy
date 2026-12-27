CREATE TABLE users (
    id              uuid PRIMARY KEY,
    username        text NOT NULL,      -- also the name of the person's folder under files/, so it never changes
    password_hash   text NOT NULL,
    is_admin        boolean NOT NULL DEFAULT false,
    totp_secret     text,
    totp_pending    text,
    totp_last_step  bigint,
    created_at      timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_username_key ON users (lower(username));

CREATE TABLE sessions (
    token_hash  text PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at  timestamptz NOT NULL
);

-- An index of what is on disk. The disk is the truth; a rescan can rebuild this (but not versions or trash).
CREATE TABLE nodes (
    id        uuid PRIMARY KEY,
    path      text NOT NULL,            -- relative to files/, e.g. "alice/docs/a.txt"
    parent    text NOT NULL,
    name      text NOT NULL,
    is_dir    boolean NOT NULL,
    size      bigint NOT NULL,
    ino       bigint NOT NULL,
    mtime_ns  bigint NOT NULL,
    trash_id  uuid
);
CREATE UNIQUE INDEX nodes_path_key ON nodes (path) WHERE trash_id IS NULL;
CREATE INDEX nodes_parent_idx ON nodes (parent) WHERE trash_id IS NULL;
CREATE INDEX nodes_trash_idx ON nodes (trash_id);

CREATE TABLE versions (
    id          uuid PRIMARY KEY,
    node_id     uuid NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    size        bigint NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX versions_node_idx ON versions (node_id, created_at);

CREATE TABLE trash (
    id          uuid PRIMARY KEY,
    path        text NOT NULL,          -- where it was
    name        text NOT NULL,
    is_dir      boolean NOT NULL,
    size        bigint NOT NULL,
    deleted_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE uploads (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target      text NOT NULL,
    length      bigint NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
