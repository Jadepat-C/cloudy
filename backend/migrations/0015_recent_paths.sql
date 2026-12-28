-- Recent looks inside the folders one can reach, not through every file there is.
CREATE INDEX nodes_path_prefix ON nodes (path text_pattern_ops) WHERE trash_id IS NULL;
DROP INDEX nodes_recent;
