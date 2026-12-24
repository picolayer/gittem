---
type: fixed
scope: secrets
---
`gm secrets sync` keeps the value it had when a secret can't be read, instead of deleting it and reporting success. It prints the source's own error, says from when the kept values are, and exits with 1.
