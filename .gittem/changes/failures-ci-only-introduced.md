---
type: changed
scope: failures
---
When only CI says a failing test is this change's, `gm failures` says what that assumes: CI doesn't list the tests it passed, so a test only a local setup runs gets the label too. It points to `gm failures --baseline` to check on the base.
