---
type: fixed
scope: hub
---
Two branches that change the same image, or another file git can't merge, are now reported as a conflict instead of merging cleanly. The same goes for files marked `-merge` or `merge=binary` in `.gitattributes`. An edit to a file another branch only renamed is no longer called a conflict.
