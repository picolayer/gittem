---
type: added
scope: code
---
Answers from the code index say how fresh they are. Each carries the commit and branch it was built at, the code files changed since then and not yet reindexed, and the files it cites that changed on disk. It also lists the files it couldn't read and why: over 8 MB, generated, minified, not UTF-8 text, or not parsed. The hub sends this in an `x-gittem-index` header on every code route. `/api/code/summary` adds `commit`, `branch` and `unparsed`. `gm mcp` adds a line under an answer only when something may be missing, and tells an agent once when its checkout isn't the one indexed.
