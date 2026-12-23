# gittem: Agentic Codebase

[![CI](https://github.com/picolayer/gittem/actions/workflows/ci.yml/badge.svg)](https://github.com/picolayer/gittem/actions/workflows/ci.yml)

gittem is an open-source code platform built for AI coding agents and developer tooling first. It runs on the machines you already own, next to GitHub. A hub indexes your repositories and watches every worktree and pull request in flight. It shows people what is happening in a web GUI, and gives agents the same knowledge over MCP: who else is changing a file, what a change breaks, which rules apply, and when CI finishes.

Status: proof of concept. License: MIT. Website: [gittem.com](https://gittem.com). What changed in each release: [CHANGELOG.md](CHANGELOG.md).

![gittem's Conflicts page: two agents changed the same line of one file, each in its own worktree](docs/images/conflicts-light.webp)

## Features

The list follows the GUI's sidebar.

**Home:** what needs attention across everything below.

**Work** ([guide](docs/guide/in-flight.md))
- [Inbox](docs/guide/inbox.md): one list of what needs you, over all projects, most urgent first.
- [Worktrees](docs/guide/in-flight.md#worktrees): every checkout, which agent made it, whether it is active, and its PR.
- [Team](docs/guide/team.md): teammates' hubs see each other's work and agents; a shared board with claims, messages that wake agents, path leases, and a shared build and index cache.
- [Pull requests](docs/guide/in-flight.md#pull-requests): a GitHub mirror of PRs, issues and project boards, with conflict risk on every PR.
- [Conflicts](docs/guide/in-flight.md#conflicts): merge conflicts between in-flight work, predicted before anyone merges.
- [Watches](docs/guide/in-flight.md#watches): wake a person or an agent when a PR merges, CI fails or a conflict appears.

**Agents** ([guide](docs/guide/agents.md))
- [Agent context](docs/guide/health.md#agent-context): the quality of CLAUDE.md, AGENTS.md and friends, and the checks that enforce them.
- [Left behind](docs/guide/in-flight.md#left-behind): what agents started, published or hold outside the repository, and how to undo each.

**Code** ([guide](docs/guide/codebase.md))
- [Code](docs/guide/codebase.md#code): symbols, references, blast radius and the dependency graph. Agents read code by symbol and search by syntax ([`read_symbol`, `find_references`, `ast_search`, `repo_map`](docs/reference/mcp.md#code-from-syntax-trees)), with 94–97% fewer tokens than ripgrep and whole-file reads ([benchmarks](https://gittem.com/benchmarks/)).
- [Services](docs/guide/codebase.md#services): the deployable units and which calls which.
- [Dependencies](docs/guide/codebase.md#dependencies): licenses, vulnerabilities, outdated packages and SBOMs.
- [Design system](docs/guide/codebase.md#design-system): components, tokens, drift, live previews and a DESIGN.md for agents.
- [Changelog](docs/guide/codebase.md#changelog): what the next release says, and whether a change has its entry.

**Health** ([guide](docs/guide/health.md))
- [Coverage](docs/guide/health.md#coverage): what tests run, over time, and what a change leaves untested.
- [Dead code](docs/guide/health.md#dead-code): code nothing uses.
- [Comments](docs/guide/health.md#comments): TODOs, placeholders, commented-out code and suppressions.

**Ship** ([guide](docs/guide/in-flight.md#jobs))
- [Jobs](docs/guide/in-flight.md#jobs): everything that ran, whether on your machines or in GitHub Actions; run commands, or only the affected tests, on the best machine.
- [CI wait](docs/guide/in-flight.md#ci-wait): where the time goes between push and merge, and which tests are flaky.

**Machines** ([guide](docs/guide/system.md))
- [Nodes](docs/guide/system.md#nodes): your laptop, always-on machines and cloud containers as one pool.
- [Resources](docs/guide/resources.md): Docker and other software agents need, started on demand and stopped when nobody uses it.

**Settings** ([guide](docs/guide/system.md#settings))
- [Secrets](docs/guide/secrets.md): what is on this machine, what agents may use, and who used it.
- Hub details, appearance, previews and the GitHub connection.

**For agents:** a plugin for Claude Code, Codex and Gemini CLI (`/plugin marketplace add picolayer/gittem`) with an [MCP server](docs/reference/mcp.md), context hooks and a workflow skill, and a [CLI](docs/reference/cli.md) (`gm check`, `gm test --affected`, `gm wait`, ...) that offers the same things: every MCP tool runs as `gm tool NAME`. See the [agent workflow](docs/guide/agents.md).

## Set up with your agent

Paste this into Claude Code, Codex, Cursor or any coding agent, started in your repository:

```text
Set up gittem in this repository. Read https://gittem.com/setup.md and follow its steps: install the gm command, start the hub, add this repository, and connect yourself over MCP and hooks. Then try its tools on this repository and on the other projects I name, and tell me what they add and how they compare with what I use now. Ask me before installing anything, and when you're done, tell me what you set up and how to undo it.
```

The agent follows [site/setup.md](site/setup.md): it installs `gm`, runs `gm up`, adds the context hooks and checks the result. Then it tries the tools on your repository and on other repositories you name, compares them with the agent rules, MCP servers, hooks, CI and other tools you already use, and tells you what gittem adds, where it overlaps, and what it changed and how to undo each part. It asks before installing anything or adding another repository, and leaves your existing setup as it is.

## Install

On Linux or macOS, install the latest release's `gm` and `gittem` commands (they are the same program) into `~/.local/bin`:

```sh
curl -fsSL https://raw.githubusercontent.com/picolayer/gittem/main/scripts/install.sh | sh
```

The archives and their SHA-256 sums are also on the [releases page](https://github.com/picolayer/gittem/releases). Elsewhere, or to run the latest code, build from source (below), or `cargo install --path crates/gm` from a clone.

## Quick start

In your repository:

```sh
gm up                          # start a hub, add the repository, connect agents through .mcp.json
gm context install claude      # context hooks for Claude Code (or codex, gemini)
```

To try it from a clone of gittem instead, with the GUI and a demo node:

```sh
(cd web && pnpm install && pnpm build) && cargo build --release
scripts/demo.sh                     # hub + this machine as a node; opens the GUI
claude mcp add gittem -- target/release/gm mcp --hub http://127.0.0.1:7420 --token <token>
```

`scripts/demo.sh` builds both parts itself and prints the MCP command with your token. Details in [getting started](docs/guide/getting-started.md).

## Documentation

Read it at [gittem.com/docs](https://gittem.com/docs/): an overview and concepts, walkthroughs of whole tasks, a page per feature, and the reference (CLI, MCP tools, HTTP API, configuration files, environment variables). Each page is also Markdown for agents ([llms.txt](https://gittem.com/llms.txt)). The source is [docs/](docs/README.md); [docs/SUMMARY.md](docs/SUMMARY.md) sets the order. Beyond the site: the [demo](docs/demo/README.md), the [vision](docs/VISION.md) and the [specs](docs/spec/).

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) covers building and testing, commit messages ([Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/)), changelog entries, CI and releases.
