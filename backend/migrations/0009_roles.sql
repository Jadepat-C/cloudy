-- Roles an administrator defines, besides the built-in ones. A grant keeps its effective rights in `perms`;
-- with a role, those are the role's rights as far as whoever shared could give them (`ceiling`).
CREATE TABLE roles (
    id     uuid PRIMARY KEY,
    name   text NOT NULL UNIQUE,
    perms  text[] NOT NULL
);
ALTER TABLE grants ADD COLUMN role_id uuid REFERENCES roles(id) ON DELETE SET NULL, ADD COLUMN ceiling text[];
