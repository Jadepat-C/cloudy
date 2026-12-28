-- "write" now means changing what is in a file. Adding, renaming, moving and deleting became "manage": whoever
-- could write could do all of it, and keeps it.
UPDATE grants SET perms = array_append(perms, 'manage') WHERE 'write' = ANY(perms);
UPDATE grants SET ceiling = array_append(ceiling, 'manage') WHERE 'write' = ANY(ceiling);
UPDATE roles SET perms = array_append(perms, 'manage') WHERE 'write' = ANY(perms);
