---
type: fixed
scope: hub
---
On Linux, the hub no longer takes nearly all of your file watches, which could keep editors and dev servers from noticing changes. It leaves out `node_modules`, build output and other ignored folders, and uses at most half of the system's limit. When that isn't enough for every worktree, it watches the ones you worked in last and says how many it left out.
