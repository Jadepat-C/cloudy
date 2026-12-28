-- What a public link allows, and a name its owner can tell it apart by.
ALTER TABLE links ADD COLUMN access text NOT NULL DEFAULT 'download'
    CHECK (access IN ('view', 'download', 'upload', 'contribute', 'edit'));
UPDATE links SET access = 'upload' WHERE upload_only;
ALTER TABLE links DROP COLUMN upload_only;
ALTER TABLE links ADD COLUMN name text NOT NULL DEFAULT '';
-- the links whose visitors are in an editing session
ALTER TABLE office_sessions ADD COLUMN link_ids uuid[] NOT NULL DEFAULT '{}';
