---
type: fixed
scope: failures
---
A failing test isn't blamed on this machine because another command in the same line wasn't found (`pytest; shfmt -l .`). Only what the failing test itself says counts, and a failed assertion is never this machine's setup.
