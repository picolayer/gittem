# Set up gittem: instructions for a coding agent

You are a coding agent (Claude Code, Codex, Gemini CLI, Cursor or another) and a person asked you to set up gittem in the repository you're working in. gittem is an open-source (MIT) platform for coding agents. A local hub indexes the repository and watches its worktrees and pull requests, and tells you what matters as you work: what your change is measured against, who else is changing a file, which tests your change reaches, when CI finishes. Source: https://github.com/picolayer/gittem.

Follow the steps in order. Each says what it changes. Ask the person before any step marked **ask**, and before anything this page doesn't describe. Don't print the hub token (`~/.gittem/hub.token`) or paste it anywhere.

## 1. Find the repository

Run `git rev-parse --show-toplevel`. Set gittem up there, not in a subfolder. If this isn't a git repository, ask the person which repository they meant and stop.

## 2. Install `gm`

Check first: `gm --version`. If it prints a version, go to step 3.

On Linux or macOS (x86_64 or arm64), **ask**, then run:

```sh
curl -fsSL https://raw.githubusercontent.com/picolayer/gittem/main/scripts/install.sh | sh
```

It downloads the latest release from GitHub, checks the archive's SHA-256, and puts `gm` and `gittem` (the same program) in `~/.local/bin`. Nothing else changes. If `~/.local/bin` isn't on `PATH`, run it as `~/.local/bin/gm` for the rest of this page and tell the person to add it.

Elsewhere, with Rust installed: `cargo install --git https://github.com/picolayer/gittem gm`. On Windows, tell the person there is no release build yet and stop.

## 3. Set the repository up

From the repository's top folder:

```sh
gm up --no-install
```

It starts a hub in the background on `http://127.0.0.1:7420` (or uses the one running), adds this repository to it, writes `.gittem/project.yaml` if missing, records the project's type checker, linter, formatter and test runner there, and adds a `gittem` entry to `.mcp.json`. It never writes the token into the repository. `--no-install` reports missing tools instead of installing them.

Read its output. If it lists missing tools, tell the person, and **ask** before running `gm up` again without `--no-install` (it installs them with the project's own commands, such as `uv sync` or `pnpm install`). `gm up --yes` also adds gittem's default tools to the project's dev dependencies: only if the person wants that.

## 4. Connect yourself

**MCP.** Claude Code, Cursor and others read `.mcp.json` when a session starts. Codex and Gemini CLI need it in their own config:

```sh
codex mcp add gittem -- gm mcp      # Codex
gemini mcp add gittem gm mcp        # Gemini CLI
```

**Hooks** put context in front of you at each moment of a session without you asking. **Ask** whether to install them for this repository only (`--project`, written to the repository's agent settings, shared with the team if committed) or for the person's account:

```sh
gm context install claude --project   # Claude Code: .claude/settings.json
gm context install codex --project    # Codex: .codex/hooks.json
gm context install gemini --project   # Gemini CLI: .gemini/settings.json
```

Leave out `--project` for the account-wide settings. If the person already uses the gittem plugin (`/plugin install gittem@gittem` in Claude Code), skip the hooks: the plugin has them, and installing both runs each hook twice.

## 5. Check that it works

```sh
gm base                      # the branch this checkout is measured against, and whether it's behind
gm test --affected --plan    # the tests the current change reaches (none on a clean checkout)
gm tool list_projects        # this repository is listed
```

`gm test --affected --plan` names the branch it compared with and why. On a checkout with no work of its own, the only changed files it counts are the ones step 3 wrote (`.gittem/project.yaml`, `.mcp.json`). If it counts hundreds, it picked the wrong default branch: set `branches: default: <branch>` in `.gittem/project.yaml` and run it again.

## 6. See what it gives this repository

Try the tools on the repository as it is, and note what each shows that wasn't easy to see before, with a concrete example from this code. They only read. Each runs from a shell as `gm tool NAME key=value`, or through MCP. Skip the ones that don't apply (`design_system` without a UI, `github` without a GitHub remote), and keep long answers to yourself.

- **Finding code:** `explore` with a question the person would ask about this code, `find_references` on a function many files use, `repo_map` of the main folder. Compare each with how you'd have found it with grep and file reads: what was faster, what was missed.
- **Changing code:** `gm test --affected --plan` and `detect_changes` on the person's current work if the checkout has some (don't make edits to try them), `conflicts`, `worktrees` (`action=list`).
- **Health:** `dependencies` (`filter=vulnerable`, then `filter=license`), `dead_code`, `comments`, `agent_rules` (inconsistencies between the agent instruction files), `architecture_docs`, `coverage`.
- **CI and pull requests**, if the remote is on GitHub and `gh` is signed in: `github`, and `ci_failure` for the last failed run.
- **This machine:** `resources` (Docker and the like, started when an agent needs them), `local_services` if there is a `.gittem/services.yaml`, `secrets`.

## 7. The person's other repositories

**Ask** which other repositories they work on. Don't search their disk for them. For each one they name:

```sh
gm onboard <path> --dry-run   # what it has and lacks: languages, tests, CI, agent rules; writes nothing
```

**Ask** before adding one to the hub: `gm onboard <path>` adds it and writes `.gittem/project.yaml` there if missing. Tools then take `project=<name>` (`gm tool list_projects` lists the names), so you can run step 6's tools on it too.

## 8. Compare with what the person uses now

Read what they already have, in the repository and in your own agent's settings, without changing any of it:

- agent instructions: `CLAUDE.md`, `AGENTS.md`, `.cursor/rules` and others (`agent_rules` lists them)
- MCP servers (`.mcp.json`, `claude mcp list`, `codex mcp list`) and hooks in the agent's settings. These configs can hold API keys: name the servers, never their settings.
- CI (`.github/workflows`), pre-commit hooks, the linters, type checkers and test runners
- code search, review bots, worktree tools, dependency and security scanners

For each area gittem covers, work out:
- what they use now
- what gittem added on this repository, from steps 6 and 7
- where the two overlap. Two MCP servers or hooks that give an agent the same thing cost context on every turn.

Say plainly where gittem added nothing, or where what they have does more. Recommend, don't change: their tools and settings stay as they are.

## 9. Tell the person

Say, briefly:
- What gittem showed on this repository and their other ones, and how it compares with what they use now: a short table of area, what they use now, what gittem showed here (one example each), and your recommendation (keep theirs, use gittem's, or use both).
- What you installed and wrote: `gm` (if you installed it), `.gittem/project.yaml`, `.mcp.json`, the hooks file if any, and `.gittem/project.yaml` in each repository you added in step 7. Suggest committing `.gittem/project.yaml` and `.mcp.json` so teammates get the same setup.
- That the hub runs in the background, logging to `~/.gittem/hub.log`, and that its web GUI is at http://127.0.0.1:7420 (the first visit asks for the token in `~/.gittem/hub.token`).
- That a new agent session picks up the MCP server and hooks. In Claude Code, they may need to approve the server in `/mcp`.
- How to undo it: `gm context install <agent> --project --remove` for the hooks; delete the `gittem` entry from `.mcp.json`; delete `.gittem/` (here and in each repository added in step 7); stop the hub with `pkill -f "gm hub --listen 127.0.0.1:7420"`; `rm ~/.local/bin/gm ~/.local/bin/gittem`; `rm -r ~/.gittem` for the hub's data.

## Using gittem from now on

- The workflow, and which tool to use when: https://gittem.com/docs/guide/agents.md
- Every MCP tool: https://gittem.com/docs/reference/mcp.md. Every MCP tool also runs as `gm tool NAME` from a shell.
- Every command: https://gittem.com/docs/reference/cli.md
- Every docs page, as Markdown: https://gittem.com/llms.txt, with walkthroughs of whole tasks (fix a bug, change shared code, run agents in parallel, CI failed).
