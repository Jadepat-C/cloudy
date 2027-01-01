-- Each signed-in browser can be told apart and ended on its own, and the sign-in log says what it was.
ALTER TABLE sessions ADD COLUMN id uuid NOT NULL DEFAULT gen_random_uuid();
ALTER TABLE sessions ADD COLUMN last_seen timestamptz;
ALTER TABLE sessions ADD COLUMN ip text;
ALTER TABLE sessions ADD COLUMN agent text;
CREATE UNIQUE INDEX sessions_id ON sessions (id);
ALTER TABLE audit ADD COLUMN agent text;
