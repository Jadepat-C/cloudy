-- When a file's content last arrived or changed here. Not its own modification time, which an upload keeps.
ALTER TABLE nodes ADD COLUMN changed_at timestamptz;
UPDATE nodes n SET changed_at = COALESCE(
    (SELECT max(a.at) FROM activity a WHERE a.node_id = n.id AND a.action NOT IN ('shared', 'link_created')),
    to_timestamp(n.mtime_ns / 1000000000.0));
ALTER TABLE nodes ALTER COLUMN changed_at SET NOT NULL, ALTER COLUMN changed_at SET DEFAULT now();

CREATE FUNCTION nodes_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.changed_at = now();
    RETURN NEW;
END $$;
CREATE TRIGGER nodes_changed BEFORE UPDATE ON nodes FOR EACH ROW
    WHEN (NEW.size IS DISTINCT FROM OLD.size OR NEW.mtime_ns IS DISTINCT FROM OLD.mtime_ns)
    EXECUTE FUNCTION nodes_changed();

CREATE INDEX nodes_recent ON nodes (changed_at DESC) WHERE NOT is_dir AND trash_id IS NULL;
