# gittem documentation

gittem is an open-source git platform built for coding agents first. It runs on your own machines, next to GitHub. A hub indexes your repositories and watches the work in flight. Agents use its tools through MCP and a CLI, and people see the same things in a web GUI. These docs explain each feature, walk through whole tasks, and list every command, tool and route.

## What it does for an agent

A coding agent without gittem greps, reads whole files, polls CI, and can't see the other agents working next to it. With gittem it can:

| Instead of | It | With |
|---|---|---|
| Grepping and reading whole files | Asks for the code a task needs, reads one function, lists who calls it | [`explore`, `read_symbol`, `find_references`](guide/code-intelligence.md) |
| Rediscovering the team's rules and history | Is told, before it edits a file, what matters there: rules, notes, who else is changing it | [Context, hooks and notes](guide/context.md) |
| Finding out at merge time that two agents changed the same lines | Sees predicted conflicts with other worktrees and open PRs before it edits | [`conflicts`](guide/in-flight.md#conflicts), [`lease_paths`](guide/team.md) |
| Running the whole test suite, or none of it | Runs the tests its change reaches, and what CI would run, here | [`gm test`](guide/tests.md), [`gm verify`](guide/checks.md) |
| Polling CI every 30 seconds | Parks the change and is woken when CI fails, a review lands or a conflict appears | [`watch`, `gm wait`](guide/ci.md) |
| Sharing one checkout, ports and database with other agents | Works in its own worktree, ready in about a second, with its own ports | [Worktrees](guide/worktrees.md) |
| Asking for `.env` files and leaving Docker running | Starts services by name with their secrets, which it never sees; gittem stops what nobody uses | [Local services](guide/local-services.md), [secrets](guide/secrets.md), [resources](guide/resources.md) |

The [benchmarks](https://gittem.com/benchmarks/) measure these against what agents use without gittem, on public repositories.

## How it fits together

```diagram
  Claude Code, Codex, Gemini CLI, any MCP client        You, in a browser or the desktop app
        │  MCP (gm mcp) · CLI (gm …) · hooks                    │  web GUI
        ▼                                                       ▼
  ┌──────────────────────────────── gm hub ────────────────────────────────┐
  │ code index · context engine · work in flight · checks · CI · team      │
  └──────┬──────────────────────────┬──────────────────────────┬───────────┘
         │                          │                          │
   your repositories          GitHub (read, and          nodes: this machine, an
   and their worktrees        your token only)           always-on box, containers
```

Everything is one binary, `gm` (also installed as `gittem`):

| Part | Command | What it is |
|---|---|---|
| Hub | [`gm hub`](reference/cli.md#gm-hub) | A server on your machine (`127.0.0.1:7420` by default). It indexes projects, watches worktrees and GitHub, runs checks and jobs, and serves the GUI and the [HTTP API](reference/api.md). |
| MCP server | [`gm mcp`](reference/cli.md#gm-mcp) | What an agent talks to. It lists a few tools by default and reaches the rest through one `gittem` tool. See [MCP tools](reference/mcp.md). |
| CLI | [`gm …`](reference/cli.md) | The same tools for people, scripts, hooks and CI. Every MCP tool also runs as `gm tool NAME`. |
| Hooks | [`gm context install`](reference/cli.md#gm-context) | Hooks for Claude Code, Codex and Gemini CLI that tell an agent what matters at the moment it matters. |
| Nodes | [`gm node`](reference/cli.md#gm-node) | Machines that run jobs for the hub: your laptop, a desktop that's always on, cloud containers. |
| GUI | `http://127.0.0.1:7420` | Pages for work in flight, the codebase, health and machines. The macOS desktop app opens the same GUI. |

Your code stays on your machines. gittem calls out only to:

- GitHub, with your own token;
- public package registries and vulnerability databases (npm, PyPI, crates.io, deps.dev, OSV), for facts about your public dependencies; `GITTEM_OFFLINE=1` turns these off;
- toolchain installers, when `gm up` installs a tool you're missing;
- your secret manager, when a person runs `gm secrets sync`;
- the hubs of teammates you pair with.

## Start here

| You want to | Read |
|---|---|
| Try it on a repository in a few minutes | [Quick start](guide/getting-started.md), or paste the [setup prompt](https://gittem.com/setup.md) into your agent |
| Know the words these docs use: hub, project, worktree, watch, lease | [Concepts](guide/concepts.md) |
| Set up an agent and know which tool to call when | [An agent's workflow](guide/agents.md) |
| See a whole task done with gittem | The walkthroughs: [fix a bug](walkthroughs/fix-a-bug.md), [change shared code](walkthroughs/change-shared-code.md), [run agents in parallel](walkthroughs/parallel-agents.md), [CI failed](walkthroughs/red-ci.md), [services and secrets](walkthroughs/services-and-secrets.md), [agent instructions](walkthroughs/agent-instructions.md), [a release](walkthroughs/release.md), [a team](walkthroughs/team.md) |
| Understand one feature | The feature pages, from [code intelligence](guide/code-intelligence.md) to [machines and jobs](guide/system.md) |
| Look up a command, tool, route, file or variable | The reference: [CLI](reference/cli.md), [MCP tools](reference/mcp.md), [HTTP API](reference/api.md), [configuration files](reference/config.md), [checks file](reference/checks.md), [environment variables](reference/environment.md) |

## For agents reading this

Every page here is Markdown at the same address with `.md` added: `https://gittem.com/docs/guide/worktrees.md`. [llms.txt](https://gittem.com/llms.txt) lists them all, and [llms-full.txt](https://gittem.com/docs/llms-full.txt) has every page in one file. To set gittem up in a repository, follow [setup.md](https://gittem.com/setup.md). Once connected, call `explore` with your task before you grep, and `check_changes` before you say you are done; [the workflow](guide/agents.md) has the rest.

## How these docs are organized

- **Start**: this overview, the [quick start](guide/getting-started.md), [concepts](guide/concepts.md) and [an agent's workflow](guide/agents.md).
- **Walkthroughs**: whole tasks, step by step, with the calls and what comes back.
- **Features**: one page each: what it's for, how it works, how to use it from an agent, the CLI and the GUI, how to configure it, and its limits.
- **Reference**: exact behavior, for looking things up.

The source of these pages is [`docs/`](https://github.com/picolayer/gittem/tree/main/docs) in the repository. Beyond them are the [feature list](FEATURES.md), the [vision](VISION.md), the [specs](spec/09-roadmap.md) and the [demo script](demo/README.md). Found something wrong? [Open an issue](https://github.com/picolayer/gittem/issues) or edit the page on GitHub.
