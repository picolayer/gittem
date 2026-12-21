---
type: fixed
scope: secrets
---
`gm run` passes a command's output through byte for byte when it redacts secrets, so binary output isn't corrupted, and shows it as it comes instead of a line at a time.
