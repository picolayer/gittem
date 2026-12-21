---
type: changed
scope: context
---
Session start and stop answer faster on large repositories: the hub keeps each watched checkout's list of untracked files and lists it again only after its watcher sees a file created, removed or renamed, a `.gitignore` changed or git's index written, and at least every 5 minutes.
