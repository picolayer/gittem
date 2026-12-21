---
type: added
scope: conflicts
---
Two pieces of work that each add a definition of the same new name in one folder (two agents each writing the same helper) are now found: the Conflicts page lists them under Breaks, the agents are told after the edit that adds it and when their session starts, the `conflicts` tool lists them as `both_add`, and a watch's `conflict` event fires. Whichever merges second would define it twice.
