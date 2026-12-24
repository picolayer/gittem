---
type: fixed
scope: ci
---
A quarantined test's failure no longer hides one that isn't a test. `gm ci quarantined` and `gm verify` now fail when a package didn't build, a test file couldn't be loaded, a test program crashed or coverage is under its limit, and `gm ci` shows that error first, before the failing tests.
