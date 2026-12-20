---
type: added
scope: docs
---
A prompt to paste into any coding agent sets gittem up in a repository: the website and README have it with a copy button. The agent follows https://gittem.com/setup.md to install `gm`, run `gm up`, add the context hooks and check the result, asking before it installs anything. It then tries gittem's tools on the repository and on other repositories the person names, compares them with what the person already uses (agent rules, MCP servers, hooks, CI, linters, scanners), and says what gittem adds and where it overlaps, without changing the existing setup. Last, it says what it changed and how to undo each part.
