---
type: fixed
scope: effects
---
Agents are no longer told that something is "still there" after it's gone: gittem looks for the container, image, worktree or branch first, and counts `docker stop` of a `--rm` container as its removal. Downloaded images are recorded too.
