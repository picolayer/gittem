---
type: security
scope: secrets
---
An agent can no longer make its own branch count as the reviewed one. The secrets policy for agents, and the version of an extension that counts as merged, come from the default branch of `origin` itself: not from a branch that the checkout's `.gittem/project.yaml` calls the default, nor from a tag or local branch named `origin/main`.
