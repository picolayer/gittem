---
type: fixed
scope: impact
---
A changed file whose name has a space, a quote or a backslash is now read by its real name in affected tests, `gm verify`, coverage of a change, history and conflict checks. Before, git's diff added a tab or quotes to the name, and the file was missed.
