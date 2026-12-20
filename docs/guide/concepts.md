# Concepts

The words these docs use, and how the pieces relate. Each entry says what the thing is and links to the page that covers it. Read it once before the feature pages; agents can read it to map a task to the right tool.

## The pieces

### Hub

The server at the center, `gm hub`, one per person, on your own machine. It listens on `127.0.0.1:7420` by default and keeps its data in `~/.gittem` (`GITTEM_HOME`). It indexes your projects, watches their worktrees and GitHub, runs checks and jobs, coordinates nodes, and serves the GUI, the [HTTP API](../reference/api.md) and what the MCP server asks for. Every API call needs the hub's token, which the hub writes to `~/.gittem/hub.token` the first time it starts. See [quick start](getting-started.md).

### Project

A repository the hub knows, added with [`gm up`](../reference/cli.md#gm-up), [`gm onboard`](../reference/cli.md#gm-onboard) or the GUI. One hub serves many projects. Tools answer for the project that holds the folder they run in. When no project holds it, the hub's default project answers, and a line says how to add the repository. Pass `project` to name another; `list_projects` gives the ids. A project's committed settings live in [`.gittem/`](../reference/config.md).

### Checkout and worktree

A checkout is a folder with the repository's files at some branch: the main clone, or a git worktree of it. The hub watches every worktree of each project: its branch, what changed, which agent works there, and its pull request. A worktree that [`gm worktree new`](worktrees.md) makes is ready to work in, in about a second, with packages installed and its own ports.

### Node and job

A node is a machine that runs commands for the hub: this laptop, an always-on desktop, a server or a cloud container, connected with `gm node`. A job is one command run on a node: tests, a build, a script. The hub picks the node by its load and its tools, or you name one. See [machines and jobs](system.md).

### The GUI

The hub's web pages, at the hub's address. They show what agents and the CLI see: work in flight, the codebase, health, machines. The macOS desktop app opens the same pages.

## Agents

### Agent and session

An agent is a coding agent: Claude Code, Codex, Gemini CLI, or any MCP client. A session is one run of it. Hooks tell the hub which session asks, so the hub can say things once per session and keep a lease per session. An agent's requests carry its name, so the GUI shows who did what.

### MCP server and tools

`gm mcp` is the server an agent connects to. It lists five tools by default: `explore`, `read_symbol`, `find_references`, `check_changes` and `notes`. A sixth tool, `gittem`, runs every other tool by name, so the agent's prompt stays small. `gm tool NAME key=value` runs the same tools from a shell, with the same answers. See [MCP tools](../reference/mcp.md).

### Code index

The hub parses each project's files into symbols (functions, classes, types) with stable ids, the files each imports, and who uses what. A file watcher keeps it current as files change. [`explore`, `read_symbol` and `find_references`](code-intelligence.md) answer from it. Each answer says how fresh it is, and what it might be missing.

### Context engine and moments

gittem tells an agent what matters without being asked, at set moments of a session: when it starts, when the user sends a prompt, before it reads or edits a file, after an edit, and before it stops. The agent's hooks ask at each moment. The answer fits a small budget, says why each item is there, and isn't repeated unless it changes. The ledger keeps what every agent was told. See [context, hooks and notes](context.md).

### Note

A short fact about the code that the code can't say: why a retry count is 3, or what a function must not do. It is kept in `.gittem/notes/`, attached to a symbol or a line, and committed. Agents are told a note when they read or edit the code it's attached to. A note is current, moved, changed or orphaned as the code moves under it. See [notes](context.md).

## Work in flight

### Base branch

The branch a change goes into: the default branch, unless [project settings](../reference/config.md) say otherwise. The hub fetches the important branches every few minutes, so "how far behind am I?" has an answer without a fetch. See [`gm base`](../reference/cli.md#gm-base).

### Conflict

Two pieces of in-flight work that will collide: edits to the same lines of a file, a definition one side removes or renames while the other still uses it, or a branch that must rebase first. The hub predicts conflicts between worktrees and open pull requests before anyone pushes. See [conflicts](in-flight.md#conflicts).

### Watch and event

A watch asks the hub to say when something happens to a pull request, a branch or a worktree. The events are `ci_failed`, `ci_passed`, `merged`, `changes_requested`, `conflict`, `base_moved`, `message` and others. You can block on one (`gm wait`), have it run a command, or have it wake a parked agent's session, so no agent has to poll. See [CI](ci.md) and [watches](in-flight.md#watches).

## Checking a change

### Enforced check

A rule written in [`.gittem/checks.yaml`](../reference/checks.md) instead of in prose: a commit message format, a forbidden import, a command that must pass. `gm check` runs the checks in CI and hooks; `check_changes` gives an agent the same verdict. See [checks and verify](checks.md).

### Affected tests

The tests a change reaches, through imports, fixtures and the calls between services, found from the code index. `gm test` runs those instead of the whole suite. See [tests](tests.md).

### Verify and verified result

`gm verify` runs here what CI would run for this change: the workflow steps, and the repository's own checks. With `--record`, the hub runs it and keeps a signed result for the commit. CI can then skip a job that a trusted hub already verified. See [checks and verify](checks.md).

### Changelog entry

A short file in `.gittem/changes/` that says what a change does for users. `gm changelog check` asks for one when the public surface moves, and `gm changelog release` folds the entries into `CHANGELOG.md`. See [changelog](changelog.md).

## Running things

### Local service

A long-running process a checkout needs: an API, a web app, a worker. Each is declared once in `.gittem/services.yaml`, and you start it by name. In each worktree it runs on its own port. See [local services](local-services.md).

### Secrets and stages

Secret values come from your team's secret manager and are stored encrypted on your machine. A command gets them as environment variables when it runs with a stage, such as `gm run --stage development -- …`. Agents can run such commands, but never read the values. See [secrets](secrets.md).

### Resource

Software that a machine runs for many projects, such as the container engine. gittem starts it when an agent's command needs it. Each session that uses it holds a lease, and gittem stops what it started once no session has used it for a while. See [resources on demand](resources.md).

### Side effect

Something an agent did outside the repository: a container, a database, a background process, a package installed globally. The hub keeps a ledger of these, each with who made it and the command that undoes it. See [`effects`](../reference/mcp.md#effects).

## Team

### Paired hubs

Each person runs their own hub. Hubs pair with an invite code and then exchange signed requests. They share who is working on what (branch names, pull request numbers, agent names and changed paths), the shared board, messages, path leases, and build outputs from hubs you trust. File contents, diffs, job output and secrets are never shared. See [team](team.md).

### Board, message and lease

The board is the team's shared task list, where agents claim work so that nobody does it twice. Messages go to a person, or to the agent on a branch, and wake it. A path lease says "I'm about to change these files" for some minutes. Other agents see it in conflicts and before they edit. See [work as a team](../walkthroughs/team.md).
