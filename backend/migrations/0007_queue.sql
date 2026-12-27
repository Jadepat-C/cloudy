-- The job queue read straight from an index, so a large backlog doesn't make each job search all of it.
-- `slow`: reading text out of a photo, which waits until the documents are done.
ALTER TABLE derived ADD COLUMN slow boolean NOT NULL DEFAULT false;
UPDATE derived d SET slow = true FROM nodes n
 WHERE n.id = d.node_id AND lower(substring(n.name from '\.([^.]*)$')) IN ('jpg','jpeg','png','gif','webp','avif','heic','heif','tif','tiff');
DROP INDEX derived_thumb_todo, derived_text_todo;
CREATE INDEX derived_thumb_todo ON derived (wanted DESC NULLS LAST, mtime_ns DESC) WHERE thumb = 0;
CREATE INDEX derived_text_todo ON derived (slow, wanted DESC NULLS LAST, mtime_ns DESC) WHERE text_state = 0;
