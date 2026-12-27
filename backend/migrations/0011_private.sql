-- the private folder: the wrapped keys (also kept in keys.json on disk) and, for files renamed there, the sealed name
CREATE TABLE private_keys (
    user_id uuid PRIMARY KEY REFERENCES users ON DELETE CASCADE,
    keys text NOT NULL
);
CREATE TABLE private_names (
    node_id uuid PRIMARY KEY REFERENCES nodes ON DELETE CASCADE,
    sealed text NOT NULL
);

-- a person's own folder as a whole can no longer be shared, as it holds the private one (the web page never offered it)
DELETE FROM links l USING nodes n, users u WHERE l.node_id = n.id AND n.path = u.username;
DELETE FROM grants g USING nodes n, users u WHERE g.node_id = n.id AND n.path = u.username;
