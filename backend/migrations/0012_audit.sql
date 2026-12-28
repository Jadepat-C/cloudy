-- Who did what to accounts, access and settings. Names are kept as text, so entries outlive what they name.
CREATE TABLE audit (
    id      uuid PRIMARY KEY,           -- time ordered
    at      timestamptz NOT NULL DEFAULT now(),
    actor   text NOT NULL,
    kind    text NOT NULL,
    target  text NOT NULL,
    detail  text NOT NULL,
    ip      text
);
CREATE INDEX audit_kind_idx ON audit (kind, id DESC);
