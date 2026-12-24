---
type: fixed
scope: secrets
---
An app in `[secrets]` can have its `path` written as `./web` or `web/`. Before, such an app got the root's secrets instead of its own, without a word. gm warns when an app's folder doesn't exist.
