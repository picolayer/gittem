# gittem documentation

What to read depends on what you want.

| You want to | Read |
|---|---|
| See everything gittem does, one line per feature | [FEATURES.md](FEATURES.md) |
| Install gittem and see it work | [guide/getting-started.md](guide/getting-started.md) |
| Learn what a page in the GUI is for and how to act on it | the [guide](#guide), one page per sidebar group |
| Set up a coding agent to use gittem | [guide/agents.md](guide/agents.md) |
| Look up a command, flag, MCP tool or API route | the [reference](#reference) |
| Give a demo | [demo/README.md](demo/README.md) |
| Understand where gittem is going | [VISION.md](VISION.md) and the [specs](#specs) |
| See how the GUI is organized, and why | [ux/user-stories.md](ux/user-stories.md); for teams, [ux/team-stories.md](ux/team-stories.md) |
| See what an agent needs from gittem over a session, and how each need is measured | [ux/agent-stories.md](ux/agent-stories.md) |
| See what we're speeding up next, and how we measure it | [ux/speed-plan.md](ux/speed-plan.md) |

## Guide

How to use each feature: the question it answers, what you see, how to act, the matching MCP tool and CLI command, and its limits. The guide follows the sidebar.

| Page | Covers |
|---|---|
| [getting-started.md](guide/getting-started.md) | Build, `scripts/demo.sh`, `gm init` / `gm onboard`, the GUI, connecting Claude Code, the desktop app |
| [in-flight.md](guide/in-flight.md) | Worktrees, Pull requests, Conflicts, Watches, Jobs |
| [codebase.md](guide/codebase.md) | Code, Services, Dependencies, Design system |
| [health.md](guide/health.md) | Agent context, Dead code, Comments |
| [secrets.md](guide/secrets.md) | Secrets: sync, `gm run`, jobs and services with secrets, what agents may use, the audit log, the limits |
| [architecture-docs.md](guide/architecture-docs.md) | Architecture docs checked against the code: broken references, what a change breaks, undocumented services |
| [changelog.md](guide/changelog.md) | A semantic changelog: what a change does to the public surface, entries per change, the CI check, releases with semantic versions |
| [worktrees.md](guide/worktrees.md) | Making worktrees ready to work in in a second, their ports, the trash, `.gittem/worktrees.yaml`, Claude Code, T3 Code, Orca and Conductor |
| [local-services.md](guide/local-services.md) | Local services: declare the API, web app and workers once, start them by name with their secrets |
| [resources.md](guide/resources.md) | Resources on demand: Docker and the like started when an agent's command needs them, stopped when no session does |
| [team.md](guide/team.md) | Teammates' hubs, the shared board, messages, path leases, the shared cache |
| [system.md](guide/system.md) | Nodes, job placement, Settings, previews and the roadmap |
| [agents.md](guide/agents.md) | The recommended workflow for a coding agent, step by step |

## Reference

Exact behavior, for looking things up.

| Page | Covers |
|---|---|
| [reference/cli.md](reference/cli.md) | Every `gm` command, its flags, exit codes and examples |
| [reference/mcp.md](reference/mcp.md) | Every MCP tool: when to call it, parameters, example result |
| [reference/api.md](reference/api.md) | The hub's HTTP API and SSE events: types, routes, how each analysis works |
| [reference/checks.md](reference/checks.md) | The `.gittem/checks.yaml` format and check kinds |

## Specs

The product direction. These describe more than is built today; the GUI marks planned features as previews.

- [VISION.md](VISION.md): thesis, pillars, users, adoption path, roadmap.
- [spec/](spec/): one document per area: code intelligence, work and review, agents and devices, build/test/ship, security, repo health, integrations, architecture, roadmap, open questions.

## UX

- [ux/user-stories.md](ux/user-stories.md): personas, user stories walked through in the GUI, the problems found, and the information architecture the sidebar follows.
- [ux/agent-stories.md](ux/agent-stories.md): what a coding agent needs from gittem from session start to clean-up, from a field run on a large monorepo, each with how it's measured and its status.
