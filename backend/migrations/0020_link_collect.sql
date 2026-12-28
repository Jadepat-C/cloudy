-- "Fill in and upload": change what is in the files that are there, and add more, but rename and delete nothing.
ALTER TABLE links DROP CONSTRAINT links_access_check;
ALTER TABLE links ADD CONSTRAINT links_access_check CHECK (access IN ('view', 'download', 'upload', 'contribute', 'edit', 'collect'));
