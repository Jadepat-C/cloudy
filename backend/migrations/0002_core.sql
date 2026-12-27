-- when a file or folder was created, so a reused inode number isn't taken for a move (0 = not recorded)
ALTER TABLE nodes ADD COLUMN btime_ns bigint NOT NULL DEFAULT 0;

ALTER TABLE users ADD COLUMN totp_recovery text[] NOT NULL DEFAULT '{}';
ALTER TABLE users ADD COLUMN disabled boolean NOT NULL DEFAULT false;

ALTER TABLE uploads ADD COLUMN modified_ms bigint;

CREATE TABLE settings (
    key    text PRIMARY KEY,
    value  text NOT NULL
);

CREATE TABLE invites (
    token_hash  text PRIMARY KEY,
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL
);
