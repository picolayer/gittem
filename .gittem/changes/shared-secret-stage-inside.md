---
type: fixed
scope: secrets
---
A shared secret with a stage's name inside its own (`STRIPE_TEST_KEY` with a `test` stage) is synced to every stage, as documented: only a prefix makes it that stage's. `gm secrets sync` lists such names, so one that belongs to another stage can be renamed.
