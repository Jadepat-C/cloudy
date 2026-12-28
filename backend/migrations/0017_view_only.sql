-- A lock that also stops any change to content. Such a row is always `locked` as well.
ALTER TABLE nodes ADD COLUMN read_only boolean NOT NULL DEFAULT false;
