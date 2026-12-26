---
type: fixed
scope: hub
---
Type checkers and language servers stay within their share of the memory: the hub remembers what each project's took and makes room before it starts one, instead of stopping it after it has grown. Checks someone waits for, and servers that are starting or answering, count too, and a server that failed to start or was given up no longer stays behind.
