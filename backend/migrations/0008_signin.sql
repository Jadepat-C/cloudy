-- Accounts made by single sign-on have no password.
ALTER TABLE users ALTER COLUMN password_hash DROP NOT NULL;
-- "Sign in again" for accounts that can't confirm with a password.
ALTER TABLE sessions ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();

-- A provider account connected to a Cloudy account. Issuer and subject never change; addresses can.
CREATE TABLE identities (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    issuer      text NOT NULL,
    subject     text NOT NULL,
    email       text,
    provider    text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (issuer, subject)
);
CREATE TABLE sso_flows (
    token_hash  text PRIMARY KEY,      -- of the cookie that ties the flow to one browser
    state       text NOT NULL,
    nonce       text NOT NULL,
    verifier    text NOT NULL,
    provider    text NOT NULL,
    link_user   uuid REFERENCES users(id) ON DELETE CASCADE,
    invite      text,
    expires_at  timestamptz NOT NULL
);
-- passkeys (used by the lock-out rule; filled in by passkey sign-in)
CREATE TABLE passkeys (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name        text NOT NULL,
    credential  bytea NOT NULL UNIQUE,
    public_key  bytea NOT NULL,      -- SubjectPublicKeyInfo, DER
    alg         integer NOT NULL,    -- COSE: -7 ES256, -257 RS256, -8 Ed25519
    sign_count  bigint NOT NULL DEFAULT 0,
    created_at  timestamptz NOT NULL DEFAULT now(),
    last_used   timestamptz
);

-- One passkey ceremony, tied to the browser that started it and usable once.
CREATE TABLE passkey_challenges (
    token_hash  text PRIMARY KEY,
    challenge   bytea NOT NULL,
    user_id     uuid REFERENCES users(id) ON DELETE CASCADE,   -- who is adding one; NULL when signing in
    expires_at  timestamptz NOT NULL
);
