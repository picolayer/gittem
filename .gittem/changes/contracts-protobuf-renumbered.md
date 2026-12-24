---
type: fixed
scope: contracts
---
Protobuf fields that move to other numbers are reported as breaking even when they have the same type, such as after a field was put in the middle or two were swapped. They used to pass as renamed.
