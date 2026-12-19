---
type: added
scope: api
---
New hub routes: `/api/failures` (a checkout's last failing run and each failure's label), `/api/changelog` (the pending entries and the change's own check), `/api/docs/check` (the architecture docs against the code), and `/api/ci/quarantined` (the tests the default branch quarantines). `/api/attention` adds `effects` (`open`, `leftovers`) and `conflicts.breaks`, and an `effects` event is sent when an agent leaves something behind or an entry is closed.
