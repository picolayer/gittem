---
type: fixed
scope: git
---
Files with non-ASCII names (such as `café.py`) are no longer missed when gittem reads a diff: changed-line coverage, `gm test --affected`, and the history the context engine reads all see them. gittem's git commands also never stop to ask for credentials, and never start an fsmonitor daemon in your repositories.
