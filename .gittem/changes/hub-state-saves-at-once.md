---
type: fixed
scope: hub
---
The hub no longer loses a save of its state when two changes land at once, such as two nodes connecting together. Such a save could fail with "couldn't save … hub-state.json: No such file or directory", or leave a file the hub could not read at its next start, which then forgot its nodes and recent jobs.
