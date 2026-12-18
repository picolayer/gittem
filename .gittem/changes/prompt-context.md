---
type: changed
scope: agents
---
The prompt hook stays quiet when a prompt names no code. Matching files are added only when the best match is exact: a path, a module or a definition the prompt names. A prompt that only shares words with the code, such as "clean up the code and make it nicer", gets nothing. On round 2's B3 dev issues and 30 vague prompts, vague prompts got no files where all 210 used to, while 54 of the 66 issues that got a useful file before still did. The hook also gives the notes on the files and functions a prompt names, and reads `name()` as a name.
