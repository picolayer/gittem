---
type: added
scope: wait
---
`gm wait --until ready` (and `wait_for` with `events: ["ready"]`) waits until a pull request is ready to merge as your repository defines it: CI passed on its last commit (the checks branch protection requires), the required approval, the reviews your team waits for (review bots included), and every review thread answered. It returns at once when that's already so, or earlier when something needs you: failed CI, requested changes, a conflict, a draft, or review threads to answer, each listed with its file, line and link. Define it under `ready:` in `.gittem/project.yaml` on the base branch: each reviewer says which base branches and paths it reviews, whether drafts, and how long it takes, so a review that won't come isn't waited for.
