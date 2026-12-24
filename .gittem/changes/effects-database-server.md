---
type: fixed
scope: effects
---
The undo for a database goes to the server it was made on. It has the port, host, user and address of the command, however they were given, and the container it ran in; it was often a plain `dropdb name`, which could drop another server's database. Without a certain server there's no undo. Dropping it with `psql` or in the container closes the entry, and gittem asks a server on this machine before it says a database is still there.
