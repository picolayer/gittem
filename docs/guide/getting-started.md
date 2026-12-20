# Getting started

This page takes you from a clone of gittem to a running hub, a project in it, the GUI open, and Claude Code connected over MCP.

gittem is one binary, `gm`. It runs as:

| Role | Command | What it does |
|---|---|---|
| Hub | `gm hub` | Serves the web GUI and the [API](../reference/api.md), indexes your projects, watches their worktrees and GitHub, and coordinates nodes. |
| Node | `gm node` | Connects a machine to the hub, reports its load and tools, and runs jobs. |
| MCP server | `gm mcp` | Gives a coding agent the hub's tools over stdio. |
| CLI | `gm check`, `gm test`, `gm wait`, ... | One-off commands for hooks, CI and agents. See the [CLI reference](../reference/cli.md). |

## Or let your agent do it

Paste this into your coding agent, started in your repository:

```text
Set up gittem in this repository. Read https://gittem.com/setup.md and follow its steps: install the gm command, start the hub, add this repository, and connect yourself over MCP and hooks. Then try its tools on this repository and on the other projects I name, and tell me what they add and how they compare with what I use now. Ask me before installing anything, and when you're done, tell me what you set up and how to undo it.
```

The steps it follows are in [site/setup.md](../../site/setup.md).

## One step: `gm up`

In any repository, `gm up` starts a hub (or uses the running one), adds the project, picks and installs its type checker, linter, formatter, test runner and coverage tool, and connects your agents through `.mcp.json`. `gm up --yes` also adds the tools the project doesn't have yet, from gittem's fast defaults (ty, ruff, pytest for Python; tsc, oxlint, vitest for TypeScript; ...). See [`gm up`](../reference/cli.md#gm-up).

The rest of this page shows the pieces one by one.

## Install

On Linux or macOS, install the latest release's `gm` and `gittem` into `~/.local/bin`:

```sh
curl -fsSL https://raw.githubusercontent.com/picolayer/gittem/main/scripts/install.sh | sh
```

`GITTEM_VERSION=0.2.0` picks a release, `GITTEM_INSTALL_DIR` another folder. The script checks each archive's SHA-256 before installing it. To build from source instead, read on.

## Build

You need Rust (cargo), Node.js with pnpm, and git. Docker is optional (for the cloud node). The `gh` CLI or a `GITHUB_TOKEN` is optional (for the Pull requests page and GitHub watches).

The hub embeds the GUI, so build the GUI first:

```sh
(cd web && pnpm install && pnpm build)
cargo build --release          # produces target/release/gm
```

To put `gm` on your `PATH`, run `cargo install --path crates/gm`.

## The quickest start: `scripts/demo.sh`

```sh
scripts/demo.sh                 # hub + this machine + a cloud node (Docker container), indexes this repo
SIM_DESKTOP=1 scripts/demo.sh   # also adds a simulated always-on "mac-mini" node, to show job placement
scripts/demo.sh ~/src/some-repo # index and run jobs against another repo
scripts/demo.sh stop
```

The script:
- builds the web GUI and `gm`;
- starts the hub on `127.0.0.1:7420` (set `PORT` to change it);
- connects this machine as a node, with the repo as its working directory;
- starts a cloud node in a Docker container, if Docker is running;
- prints the GUI URL and the Claude Code MCP command, and opens the GUI.

Logs go to `target/demo/*.log`. The token is kept in `~/.gittem/hub.token` (created if missing).

## Running the pieces yourself

```sh
gm hub --repo ~/src/my-repo                     # hub on 127.0.0.1:7420
gm node --token <token> --workdir ~/src/my-repo # this machine as a node
```

The hub prints a URL like `http://127.0.0.1:7420/?token=<token>`. Open it once: the GUI stores the token and removes it from the address bar. If the token is ever rejected, the GUI asks you to paste it.

The hub's token comes from `--token`, else `GITTEM_TOKEN`, else `~/.gittem/hub.token` (created if missing). The other commands read `GITTEM_HUB` and `GITTEM_TOKEN` from the environment, so you can export them once instead of passing `--hub` and `--token` each time.

## Add a project

A hub can serve several projects (repositories). Add them in any of these ways:

| You have | Run | What happens |
|---|---|---|
| An empty folder | `gm init [path]` | `git init -b main`, `.gittem/project.yaml`, an empty `.gittem/checks.yaml` with an example, `AGENTS.md`, `CLAUDE.md` (which imports `AGENTS.md`) and `.gitignore`, then adds the project to the hub. Existing files are never overwritten. |
| An existing repository | `gm onboard [path]` | Indexes it and reports git, the GitHub origin and sign-in, languages, test files and runners, CI/CD, agent rule files and gaps, checks (and how many prose rules could become checks), and the services map. Writes only `.gittem/project.yaml` (if missing) and adds the project to the hub. `--dry-run` writes nothing. |
| A path, and a running hub | `gm hub --repo PATH` | Adds PATH if needed and makes it the default project. |

`gm init` on a folder that already has code onboards it instead. Projects are remembered in `~/.gittem/hub-projects.json`. Switch between them in the GUI's top bar.

## Open the GUI

The sidebar is grouped by what you are doing:

| Group | Pages | Guide |
|---|---|---|
| Home | What needs attention, across everything below | |
| In flight | Worktrees, Team, Pull requests, Conflicts, Watches, Jobs, Left behind, CI wait | [in-flight.md](in-flight.md) |
| Codebase | Code, Services, Dependencies, Changelog, Design system | [codebase.md](codebase.md) |
| Health | Agent context, Coverage, Dead code, Comments | [health.md](health.md) |
| System | Nodes, Secrets, Settings | [system.md](system.md), [secrets.md](secrets.md) |

Press ⌘K to search. Pages that show sample data (previews of planned features) are hidden unless you turn on **Settings → Show previews**. See [system.md](system.md#previews-and-the-roadmap).

## Connect Claude Code (MCP)

```sh
claude mcp add gittem -- gm mcp --hub http://127.0.0.1:7420 --token <token>
```

Use `target/release/gm` instead of `gm` if it isn't on your `PATH`. `scripts/demo.sh` prints this command with your token filled in.

Start Claude Code inside the project (or one of its worktrees). Some tools, such as `conflicts` and `watch`, use the directory `gm mcp` runs in to find "your" work.

Any agent that speaks MCP over stdio works the same way: run `gm mcp --hub <url> --token <token>` as its server command. What the agent can do with it is in [agents.md](agents.md), and every tool is in the [MCP reference](../reference/mcp.md).

## Add another machine

1. Start the hub with `--listen 0.0.0.0:7420` so other machines can reach it.
2. On the other machine, run `gm node --hub http://<hub-ip>:7420 --token <token> --kind desktop`.

Anyone with the token can run commands on your nodes, so only share it on networks you trust. More in [system.md](system.md#nodes).

## Desktop app (macOS)

```sh
cd desktop && pnpm install && pnpm start   # dev: uses ../target/release/gm
cd desktop && pnpm dist                    # builds dist/mac-arm64/gittem.app with gm bundled (unsigned)
```

The app connects to a hub already running on `127.0.0.1:7420`, such as one started by `scripts/demo.sh`. If there isn't one, it asks for a repository, starts `gm hub` for it, and joins this machine as a node. It stays in the menu bar while windows are closed, so the machine keeps working as a node. It only stops processes it started itself. Logs are in `~/Library/Logs/gittem/`.

## Next

- [agents.md](agents.md): the workflow for a coding agent.
- [in-flight.md](in-flight.md): run several agents at once without collisions.
- [../reference/checks.md](../reference/checks.md): turn prose rules into checks.
