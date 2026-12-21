---
type: fixed
scope: context
---
A hub that takes connections but doesn't answer no longer adds seconds to every tool call: after two timeouts in a row the hooks leave it alone for 30 seconds before they ask again.
