---
type: added
scope: agents
---
When an agent greps for a function, class or method, through Claude Code's Grep tool or `grep`, `rg` or `git grep` in the shell, the context hook adds where it's defined, the files that use it and the notes on it. Searches for other text, and other commands, get nothing. Install or update the hooks with `gm context install claude` to add the Grep and Bash matchers.
