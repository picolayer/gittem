---
type: added
scope: impact
---
`gm deploy --affected` lists the services, web apps, functions and jobs a change ships in: those it edits, those whose code uses what it edits, and those whose build includes a local package it edits (a .NET project reference, a workspace package, a Cargo path dependency). Agents get it from `detect_changes` with `deploys: true`, the hub from `/api/code/changes?deploys=true`, and the worktree view shows it under **What the change reaches**.
