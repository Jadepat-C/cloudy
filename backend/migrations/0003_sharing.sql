CREATE TABLE groups (
    id    uuid PRIMARY KEY,
    name  text NOT NULL UNIQUE
);
CREATE TABLE group_members (
    group_id  uuid NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    user_id   uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, user_id)
);
-- Who else may use a file or folder (and everything in it). Keyed by node, so it follows moves and renames.
CREATE TABLE grants (
    id        uuid PRIMARY KEY,
    node_id   uuid NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    user_id   uuid REFERENCES users(id) ON DELETE CASCADE,
    group_id  uuid REFERENCES groups(id) ON DELETE CASCADE,
    perms     text[] NOT NULL,
    CHECK ((user_id IS NULL) <> (group_id IS NULL)),
    UNIQUE NULLS NOT DISTINCT (node_id, user_id, group_id)
);
CREATE TABLE links (
    id             uuid PRIMARY KEY,
    token_hash     text NOT NULL UNIQUE,
    node_id        uuid NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    created_by     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    upload_only    boolean NOT NULL,
    password_hash  text,
    expires_at     timestamptz,
    created_at     timestamptz NOT NULL DEFAULT now()
);
-- limit per top folder (a person's, or "Shared/name")
CREATE TABLE quotas (
    top    text PRIMARY KEY,
    bytes  bigint NOT NULL
);
CREATE TABLE favourites (
    user_id  uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    node_id  uuid NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, node_id)
);
CREATE TABLE tags (
    user_id  uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    node_id  uuid NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    tag      text NOT NULL,
    PRIMARY KEY (user_id, node_id, tag)
);
