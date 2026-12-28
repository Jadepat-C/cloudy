-- A locked file or folder can't be deleted, moved or renamed, nor can anything inside a locked folder.
ALTER TABLE nodes ADD COLUMN locked boolean NOT NULL DEFAULT false;
CREATE INDEX nodes_locked ON nodes (path) WHERE locked AND trash_id IS NULL;
