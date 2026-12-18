---
type: fixed
scope: changelog
---
When `gm changelog` can't read an entry, the error names its file. Hidden files in `.gittem/changes`, such as the `._name.md` files macOS leaves on other filesystems, are no longer read as entries.
