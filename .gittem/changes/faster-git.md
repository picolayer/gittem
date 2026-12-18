---
type: changed
---
Faster on macOS and in big repositories: gittem calls git directly instead of through Xcode's `/usr/bin/git` shim (about 7 ms saved per call), and taking a ready worktree on a 300,000-file repository went from about 3.8 seconds to 0.3–0.5.
