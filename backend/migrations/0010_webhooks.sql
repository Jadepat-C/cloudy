-- Addresses an administrator wants told about changes to the files they can see.
CREATE TABLE webhooks (
    id           uuid PRIMARY KEY,
    user_id      uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    url          text NOT NULL,
    secret       text NOT NULL,          -- encrypted; signs what is sent
    last_result  text,
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE webhook_queue (
    id        uuid PRIMARY KEY,
    hook_id   uuid NOT NULL REFERENCES webhooks(id) ON DELETE CASCADE,
    node_id   uuid NOT NULL REFERENCES nodes(id) ON DELETE CASCADE,
    actor     text NOT NULL,
    action    text NOT NULL,
    detail    text NOT NULL,
    at        timestamptz NOT NULL DEFAULT now(),
    tries     integer NOT NULL DEFAULT 0,
    next_try  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX webhook_queue_due ON webhook_queue (next_try, id);
