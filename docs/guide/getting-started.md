# Quick start

In about five minutes you'll have a hub running on your machine, your repository in it, your coding agent connected over MCP and hooks, and the GUI open. You need Linux or macOS and git. The `gh` CLI or a `GITHUB_TOKEN` is optional: it adds pull requests, CI and watches.

## Let your agent do it

Paste this into your coding agent (Claude Code, Codex, Cursor or any agent that speaks MCP), started in your repository:

```prompt
Set up gittem in this repository. Read https://gittem.com/setup.md and follow its steps: install the gm command, start the hub, add this repository, and connect yourself over MCP and hooks. Then try its tools on this repository and on the other projects I name, and tell me what they add and how they compare with what I use now. Ask me before installing anything, and when you're done, tell me what you set up and how to undo it.
```

The steps it follows are in [setup.md](../../site/setup.md). It asks before installing anything and ends by telling you how to undo what it did. To do the same by hand, read on.

## 1. Install

Install the latest release's `gm` and `gittem` (the same program under two names) into `~/.local/bin`:

```sh
curl -fsSL https://raw.githubusercontent.com/picolayer/gittem/main/scripts/install.sh | sh
```

The script checks each archive's SHA-256 before installing it. `GITTEM_VERSION=0.2.0` picks a release and `GITTEM_INSTALL_DIR` another folder. To build from source instead, see [build from source](#build-from-source).

## 2. Set up your repository: `gm up`

In your repository:

```sh
gm up
```

`gm up` starts a hub in the background (or uses the one running), adds the repository as a project, works out its type checker, linter, formatter, test runner and coverage tool, installs what the project declares but hasn't installed, and adds gittem's MCP server to `.mcp.json`. Run it again any time: what's done is kept. `gm up --yes` also adds the tools the project doesn't have yet, from gittem's defaults; `--no-install` installs nothing. Every step is in [`gm up`](../reference/cli.md#gm-up).

```text
$ gm up
✓ started a hub at http://127.0.0.1:7420 (log: ~/.gittem/hub.log)
✓ project shop (settings written to .gittem/project.yaml): added to http://127.0.0.1:7420
✓ toolchain recorded in .gittem/project.yaml (tools:), so teammates and agents use the same ones
…
✓ agents: gittem's MCP tools added to .mcp.json (Claude Code, Cursor and others read it)
✓ warming up: type checkers and the code index start in the background
```

Commit `.gittem/project.yaml` and `.mcp.json` so teammates and their agents get the same setup.

## 3. Connect your agent

Claude Code and Cursor read `.mcp.json`, so they find gittem's tools the next time they start in the repository (Claude Code may ask you to approve the server in `/mcp`). Then add the hooks, which tell the agent what matters before it reads or edits a file:

```sh
gm context install claude    # or codex, or gemini
```

Or install gittem as a plugin, which brings the MCP server, the hooks and a skill with the workflow together. Use the plugin or `gm context install`, not both, or each hook runs twice:

```sh
# in Claude Code
/plugin marketplace add picolayer/gittem
/plugin install gittem@gittem
```

Other agents: run `gm mcp` as an MCP server over stdio; it finds the hub and its token by itself. [An agent's workflow](agents.md#setup) covers Codex and Gemini CLI, and the [MCP reference](../reference/mcp.md) every tool.

Start the agent inside the checkout or worktree it works on: tools like `conflicts` and `watch` use that folder to find the agent's own branch.

## 4. Try it

Ask your agent about your code, for example "where do we retry failed payments?". It calls `explore` instead of grepping. You can call the same tools from a shell:

```sh
gm explore "where do we retry failed payments"            # files and functions for a question
gm tool read_symbol name=retry_payment                    # one function's code
gm tool find_references name=retry_payment                # who calls it, grouped by caller
gm check                                                  # the repository's enforced rules
```

The [walkthroughs](../walkthroughs/fix-a-bug.md) show whole tasks done this way.

## 5. Open the GUI

The hub serves its GUI at http://127.0.0.1:7420. The first visit asks for the token, which is in `~/.gittem/hub.token`; `gm hub` also prints a URL with the token in it. Each group in the sidebar answers one question:

| Group | Question | Pages | Guide |
|---|---|---|---|
| Home | What needs me? | Counts that need attention, across everything below | |
| Work | What's happening right now? | Worktrees, Team, Pull requests, Conflicts, Watches | [work in flight](in-flight.md) |
| Agents | What are my agents doing? | Agent context, Left behind | [agent context](health.md#agent-context), [left behind](in-flight.md#left-behind) |
| Code | What is this code? | Code, Services, Dependencies, Design system, Changelog | [codebase map](codebase.md) |
| Health | Is the code getting better or worse? | Coverage, Dead code, Comments | [health](health.md) |
| Ship | What's running and live? | Jobs, CI wait | [jobs](in-flight.md#jobs), [CI wait](in-flight.md#ci-wait) |
| Machines | What runs the work? | Nodes, Resources | [machines](system.md), [resources](resources.md) |
| Settings | How is it set up? | Settings, Secrets | [settings](system.md#settings), [secrets](secrets.md) |

Press ⌘K to search. Pages that show sample data (previews of planned features) are hidden unless you turn on **Settings → Show previews**.

## Start the hub at login

`gm up` starts the hub in the background, and a restart of the machine ends it. `gm hub install` starts it at every login. `gm hub status` says whether it runs, and `gm hub stop` stops it. See [`gm hub`](../reference/cli.md#gm-hub).

## Undo it

`gm down` in the repository takes gittem out of it: the hub forgets it (and stops when it was the last project), and gittem's entries leave `.mcp.json` and the agent settings. It lists what is left, such as `.gittem/` and the hub's data, with the command that removes each; `gm down --purge` deletes those too, after asking. A Claude Code plugin is removed with `/plugin`.

## More ways to run it

The rest of this page is for running the pieces one by one, adding machines, the desktop app, and building from source.

## A demo from a clone: `scripts/demo.sh`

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

The hub prints a URL like `http://127.0.0.1:7420/?token=<token>`. Open it once: the GUI stores the token and removes it from the address bar. When its output goes to a file, the hub leaves the token out and says where it is (`~/.gittem/hub.token`). If the token is ever rejected, the GUI asks you to paste it.

The hub's token comes from `--token`, else `GITTEM_TOKEN`, else `~/.gittem/hub.token` (created if missing). The other commands read `GITTEM_HUB` and `GITTEM_TOKEN` from the environment, so you can export them once instead of passing `--hub` and `--token` each time.

## Add a project

A hub can serve several projects (repositories). Add them in any of these ways:

| You have | Run | What happens |
|---|---|---|
| An empty folder | `gm init [path]` | `git init -b main`, `.gittem/project.yaml`, an empty `.gittem/checks.yaml` with an example, `AGENTS.md`, `CLAUDE.md` (which imports `AGENTS.md`) and `.gitignore`, then adds the project to the hub. Existing files are never overwritten. |
| An existing repository | `gm onboard [path]` | Indexes it and reports git, the GitHub origin and sign-in, languages, test files and runners, CI/CD, agent rule files and gaps, checks (and how many prose rules could become checks), and the services map. Writes only `.gittem/project.yaml` (if missing) and adds the project to the hub. `--dry-run` writes nothing. |
| A path, and a running hub | `gm hub --repo PATH` | Adds PATH if needed and makes it the default project. |

`gm init` on a folder that already has code onboards it instead. Projects are remembered in `~/.gittem/hub-projects.json`. Switch between them in the GUI's top bar.

## Connect an agent by hand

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

## Build from source

You need Rust (cargo), Node.js with pnpm, and git. Docker is optional (for the cloud node). The hub embeds the GUI, so build the GUI first:

```sh
git clone https://github.com/picolayer/gittem && cd gittem
(cd web && pnpm install && pnpm build)
cargo build --release          # produces target/release/gm
cargo install --path crates/gm # puts gm and gittem on your PATH
```

## Next

- [Concepts](concepts.md): the words these docs use.
- [An agent's workflow](agents.md): which tool to call at each step of a task.
- [Fix a bug, issue to merge](../walkthroughs/fix-a-bug.md): a whole task, step by step.
- [Run agents in parallel](../walkthroughs/parallel-agents.md): several agents at once without collisions.
- [Checks file](../reference/checks.md): turn prose rules into checks.
