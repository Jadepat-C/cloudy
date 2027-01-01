-- An address counts for signing in only once it is known to be the person's: set by an admin, or confirmed by a link.
ALTER TABLE users ADD COLUMN email_verified boolean NOT NULL DEFAULT false;
ALTER TABLE users ADD COLUMN must_change_password boolean NOT NULL DEFAULT false;
-- administrators typed their own; the first of any pair that share one keeps it
UPDATE users SET email_verified = true
 WHERE id IN (SELECT DISTINCT ON (lower(email)) id FROM users WHERE is_admin AND email IS NOT NULL ORDER BY lower(email), created_at);
CREATE UNIQUE INDEX users_verified_email ON users (lower(email)) WHERE email_verified;

-- links sent by email: to choose a new password, or to confirm the address
CREATE TABLE email_tokens (
    token_hash  text PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind        text NOT NULL CHECK (kind IN ('reset', 'confirm')),
    email       text NOT NULL,
    expires_at  timestamptz NOT NULL
);
