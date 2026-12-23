---
type: fixed
scope: hub
---
The hub uses far less memory. Type checkers and language servers it keeps running now stop after a few idle minutes (they could stay for hours), share a memory budget, and give way when the machine runs low. On Linux the hub returns memory after reading CI history instead of holding on to gigabytes, and reading it takes much less.
