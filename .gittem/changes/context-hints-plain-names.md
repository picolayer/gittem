---
type: fixed
scope: context
---
Agents get far fewer, better hints about code their prompts and searches name. A turn nobody typed, such as a background task's notification, gets nothing. A word only becomes a hint when it is written like code (`snake_case`, `CamelCase`, `Class.method`, `call()`, in backticks), isn't a common English or programming word, is defined in three places at most and used in 50 files at most; plain words in a grep (`impact`, `Fix|Bug`) and words in a long pasted text no longer count. A session gets at most three such hints from one prompt to the next, and never the same one twice. `context: hints:` in `.gittem/project.yaml` makes them stricter (`exact`) or turns them `off`.
