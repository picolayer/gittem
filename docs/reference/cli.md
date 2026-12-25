# CLI reference (`gm`)

`gm` is the single gittem binary. Build it with `cargo build --release` (it lands in `target/release/gm`) or install it with `cargo install --path crates/gm`, which installs `gm` and `gittem`. `gittem` is the same command under its full name: `gittem verify` runs `gm verify`. See [getting started](../guide/getting-started.md).

```
gm <COMMAND>
```

| Command | What it does |
|---|---|
| [`gm up`](#gm-up) | Set a repository up for work with agents, in one step |
| [`gm init`](#gm-init) | Start a new project: git, `gittem.toml`, `AGENTS.md`, and add it to the hub |
| [`gm onboard`](#gm-onboard) | Bring an existing repository into gittem and report what it has |
| [`gm hub`](#gm-hub) | Run a hub: web GUI, API, code index, node coordinator |
| [`gm node`](#gm-node) | Connect this machine to a hub as a node |
| [`gm mcp`](#gm-mcp) | Stdio MCP server for coding agents |
| [`gm tool`](#gm-tool) | Run any of the MCP server's tools from the command line |
| [`gm wait`](#gm-wait) | Block until something happens to a PR or branch |
| [`gm ci`](#gm-ci) | Why CI failed: the failing tests and the log lines around them. `gm ci report`: where the time goes between push and merge. `gm ci flaky`: tests that pass on a re-run. `gm ci times`: where a run's time goes, and uneven shards. `gm ci verified`: skip a CI job a trusted hub verified. `gm ci escapes`: failures on the default branch the PRs' checks missed. `gm ci quarantine`, `gm ci quarantined`: flaky tests that don't block |
| [`gm github`](#gm-github) | What the hub uses of GitHub's request limits; connect a GitHub App, with a limit of its own |
| [`gm generate`](#gm-generate) | Regenerate the generated files a change makes stale, in order; `--check` names them |
| [`gm check`](#gm-check) | Verify the enforced rules in `gittem.toml` |
| [`gm config`](#gm-config) | The settings files, what is wrong with them, and moving older ones into `gittem.toml` |
| [`gm tools`](#gm-tools) | The project's type checker, linter, formatter, tests and coverage per language |
| [`gm diag`](#gm-diag) | Type-check and lint, showing only the problems the change introduced |
| [`gm test`](#gm-test) | Run only the tests a change affects |
| [`gm failures`](#gm-failures) | Whether failing tests are your change's: this change's, failing on the base too, flaky, or this machine's setup |
| [`gm verify`](#gm-verify) | Run what CI would run for this change, here, before the push. `--record`: the hub runs it and keeps a signed result |
| [`gm verified`](#gm-verified) | The signed result of `gm verify --record` for a commit, and whether it checks out |
| [`gm base`](#gm-base) | How far this branch is behind its base, and whether to rebase now; the important branches the hub keeps current |
| [`gm changelog`](#gm-changelog) | What a change does to the public surface; changelog entries, the check, releases |
| [`gm docs`](#gm-docs) | Architecture docs checked against the code; the docs that name a file |
| [`gm coverage`](#gm-coverage) | Test coverage, kept per commit; which changed lines no test runs |
| [`gm deps`](#gm-deps) | Dependencies, licenses and vulnerabilities |
| [`gm sbom`](#gm-sbom) | Write a software bill of materials |
| [`gm design`](#gm-design) | Design system: tokens, components, DESIGN.md, live gallery |
| [`gm index`](#gm-index) | Index a repository locally and print a summary |

`gm --version` prints the version. `gm help <command>` or `gm <command> --help` prints a command's flags.

## Environment

The ones you're most likely to set. [Environment variables](environment.md) has every variable gittem reads, and the ones it sets for the commands it runs.

| Variable | Meaning |
|---|---|
| `GITTEM_HUB` | Hub URL for every command that talks to a hub (default `http://127.0.0.1:7420`) |
| `GITTEM_TOKEN` | Hub token. Without it, commands read `$GITTEM_HOME/hub.token`, which the hub creates when no token is given; `gm node` needs it given |
| `GITTEM_HOME` | gittem's data folder (default `~/.gittem`): token, projects, watches, caches |
| `GITTEM_OFFLINE=1` | Don't look up packages on public registries |
| `GITTEM_DIAGNOSTICS=off` | The hub doesn't type-check and lint worktrees after edits (`diagnostics` and `check_changes` still check on request) |
| `GITHUB_TOKEN`, `GH_TOKEN` | GitHub access for the hub; otherwise the `gh` CLI's sign-in is used |
| `GITTEM_FETCH=off` | The hub doesn't fetch the important branches in the background (`gm base --refresh` still fetches) |
| `GITTEM_DEMO=1` | This hub is a demo: it says so when it pairs, and teammates' hubs label its people and messages as made up |

## Exit codes

Every command exits `0` on success, `1` on an error, and `3` when it needs a hub and none answers (start one with `gm up`), except:

| Command | Codes |
|---|---|
| `gm check` | `0` OK (warnings allowed, or no checks file); `1` an `error` check failed; `2` the checks file is invalid |
| `gm wait` | `0` the event happened; `2` it was a failure (CI failed, changes requested, a conflict, a job failed); `124` `--timeout` passed; `1` the watch expired or was removed |
| `gm test` | the tests' own exit code; `0` when nothing is affected |
| `gm failures` | `0` whatever the labels say: it reports |
| `gm diag` | `1` when the change introduced an error |
| `gm docs check` | `1` when a reference is broken; with `--base`, only references the change breaks or broken ones in docs it edits |
| `gm changelog check` | `1` when the change moves the public surface without an entry, or can break callers and no entry says whether it does |
| `gm deps --check` | `1` on license errors or a lockfile it can't read, or with `--fail-on`, on vulnerabilities at or above that severity or packages that weren't looked up |

---

## `gm up`

Everything a developer, or their agent, needs in a repository, in one command. Run it again any time: each step that is already done is kept.

```
gm up [PATH] [--yes] [--no-install] [--hub <URL>]
```

1. **Hub.** Uses the hub at `--hub` (`GITTEM_HUB`, default `http://127.0.0.1:7420`), or starts one in the background (log in `~/.gittem/hub.log`).
2. **Project.** Onboards the repository (writes `gittem.toml` if missing) and adds it to the hub. An empty folder gets a new project, as with `gm init`.
3. **Toolchain.** Resolves the type checker, linter, formatter, test runner and coverage tool per language (see [`gm tools`](#gm-tools)) and records them as `[tools]` in `gittem.toml`, so teammates and agents use the same ones. A `[tools]` section already there is kept.
4. **Language toolchains.** For each language the repository uses, the package manager or SDK it needs, if missing: uv (Python), pnpm and Node.js (the version from `.nvmrc`, `.node-version` or `engines.node`), the .NET SDK (the channel from `global.json` or the projects' target frameworks), rustup. With `--yes` they are installed with their official installers, for your user only. gm finds them in their standard folders (`~/.local/bin`, `~/.dotnet`, `~/.cargo/bin`, pnpm's home) even before your shell's `PATH` includes them.
5. **Install.** Tools the project declares but hasn't installed are installed with the project's own command for that language (`uv sync`, `cd dashboard && pnpm install`, `dotnet restore`, `cargo fetch`). Nothing in the project's files changes. With `--yes`, tools the project doesn't have yet are added from gittem's defaults, one command per folder (`uv add --dev ty ruff pytest pytest-cov`). Commands run without a shell. `--no-install` skips this step.
6. **Agents.** Adds the gittem MCP server to `.mcp.json` (read by Claude Code, Cursor and others), merging with the servers already there. No token is written: `gm mcp` reads it from `~/.gittem/hub.token`. In a project with secrets, it also offers [settings for Claude Code and Codex](../guide/secrets.md#what-gm-up-sets-in-your-agents), shown as a diff first; not with `--no-install`.
7. **Warm-up.** Asks the hub to start the resident type checkers for this checkout, so an agent's first `diagnostics` call is fast.

| Flag | Meaning |
|---|---|
| `--yes` | Also add the tools the project doesn't have yet, from gittem's defaults, and agree to the agents' settings for secrets |
| `--no-install` | Install nothing; only report what is missing |
| `--hub <URL>` | Hub to use or start (default `GITTEM_HUB`, else `http://127.0.0.1:7420`) |

```
$ gm up --yes
✓ started a hub at http://127.0.0.1:7420 (log: ~/.gittem/hub.log)
✓ project newbie (settings written to gittem.toml): added to http://127.0.0.1:7420
✓ toolchain recorded in gittem.toml ([tools]), so teammates and agents use the same ones
  running in .: uv add --dev ty ruff pytest pytest-cov
✓ uv add --dev ty ruff pytest pytest-cov in .
✓ python typecheck: ty
✓ python lint: ruff
…
✓ agents: gittem's MCP tools added to .mcp.json (Claude Code, Cursor and others read it)
✓ warming up: type checkers and the code index start in the background

Ready in 1.4s.
```

On a 22,000-file monorepo with Python, TypeScript and C# it takes about 6 s, most of it the onboarding scan.

## `gm down`

Undoes `gm up` in a repository.

```
gm down [PATH] [--purge [--yes]] [--hub <URL>]
```

1. The hub forgets the project. If it has no other one, it stops, and no longer starts at login.
2. gittem's entries come out of `.mcp.json` and the repository's agent settings (`.claude/settings.json`, `.codex/hooks.json`, `.gemini/settings.json`). Other tools' entries stay, and a file with nothing else in it is removed. In the last project, so do the settings `gm up` added to Claude Code and Codex for secrets.
3. What holds your settings or data stays, and is listed with the command that removes each: `.gittem/`, hooks installed for every repository, the hub's data folder, and `gm` itself.

| Flag | Meaning |
|---|---|
| `--purge` | Also delete `.gittem/` and, when no other project uses the hub, its data folder (token, secrets store, caches, history). Lists them and asks first. |
| `--yes` | Don't ask before `--purge` deletes |
| `--hub <URL>` | The hub to leave (default `GITTEM_HUB`, else `http://127.0.0.1:7420`) |

## `gm init`

Start a new project here (or in `PATH`): `git init -b main`, `gittem.toml` (with an example check), `AGENTS.md`, `CLAUDE.md` (which imports `AGENTS.md`) and `.gitignore`, then add it to the hub. Existing files are never overwritten. A folder that already has code is onboarded instead (see `gm onboard`); a folder that is already a gittem project just reports its status.

```
gm init [OPTIONS] [PATH]        # PATH defaults to .
```

| Flag | Meaning |
|---|---|
| `--name <NAME>` | Project name |
| `--hub <HUB>` | Hub URL (env `GITTEM_HUB`, default `http://127.0.0.1:7420`) |
| `--token <TOKEN>` | Hub token (env `GITTEM_TOKEN`, else `~/.gittem/hub.token`) |
| `--no-hub` | Don't add the project to a hub |
| `--json` | Print the result as JSON |

```sh
mkdir my-service && gm init my-service
```

## `gm onboard`

Bring an existing repository into gittem. It indexes the repository and reports git, the GitHub origin and sign-in, languages, test files and runners, CI/CD, agent rule files and gaps, checks (and how many prose rules could become checks), and the services map. It writes only `gittem.toml` (if missing) and adds the project to the hub. Existing files are never changed.

```
gm onboard [OPTIONS] [PATH]     # PATH defaults to .
```

| Flag | Meaning |
|---|---|
| `--name <NAME>` | Project name |
| `--hub <HUB>` | Hub URL (env `GITTEM_HUB`) |
| `--token <TOKEN>` | Hub token (env `GITTEM_TOKEN`, else `~/.gittem/hub.token`) |
| `--no-hub` | Don't add the project to a hub |
| `--dry-run` | Only report: write nothing, don't contact the hub |
| `--json` | Print the report as JSON |

```sh
gm onboard ~/src/monorepo --dry-run
```

## `gm hub`

Run a hub: the web GUI, the [API](api.md), the code index and the node coordinator. It watches every project and its worktrees and reindexes on change.

```
gm hub [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--listen <ADDR>` | Address to listen on (default `127.0.0.1:7420`). Use `0.0.0.0:7420` to let other machines join. |
| `--repo <PATH>` | Repository to index and sync to nodes. Added as a project if needed and made the default. |
| `--token <TOKEN>` | Access token (default `GITTEM_TOKEN`, else `~/.gittem/hub.token`, created if missing) |
| `--name <NAME>` | Display name of the hub (default `personal hub`) |
| `--team-listen <ADDR>` | Also listen here for teammates' hubs, e.g. your Tailscale address `100.x.y.z:7421`. Only the signed `/team/*` routes are served there. See [Team](../guide/team.md). |
| `--team-url <URL>` | The URL teammates use to reach the team listener, when it isn't `http://<team-listen>` |
| `--mcp-listen <ADDR>` | Also listen here for coding agents on other machines, e.g. `100.x.y.z:7422`. Only `/mcp` is served there, with a key from `gm hub key add`. See [MCP over HTTP](mcp.md#over-http). |

```sh
gm hub --repo ~/src/my-repo
gm hub --listen 0.0.0.0:7420 --repo ~/src/my-repo   # reachable from other machines
```

The hub prints the GUI URL with the token. Anyone with the token can run commands on your nodes.

| Subcommand | Does |
|---|---|
| `gm hub install [flags]` | Starts the hub now and at every login, with the flags above: a launchd agent on macOS (`~/Library/LaunchAgents/com.gittem.hub.plist`), a systemd user unit on Linux (`~/.config/systemd/user/gittem-hub.service`). It restarts after a crash. Replaces a hub already running on the port. The token isn't written to the file. |
| `gm hub uninstall` | Stops it and no longer starts it at login. Its data stays. |
| `gm hub stop` | Stops the hub on this machine, however it was started |
| `gm hub key add <MACHINE>` | Makes a key with which an agent on that machine or in that container reads code from this hub [over MCP](mcp.md#over-http). `--project <ID>` (repeatable) says what it opens, or `--all-projects`. The key is shown once. People only. |
| `gm hub key list` | The keys, what each opens and whether it was used since the hub started. `--json` for scripts. |
| `gm hub key revoke <KEY>` | Takes a key back, by name or id. It stops working at once. People only. |
| `gm hub status` | The version, address, process and projects of the hub running here, and whether it starts at login. Exits 1 when none runs. |

`uninstall`, `stop` and `status` take `--port` (default 7420). `key` takes `--hub` and `--token` like other commands.

```sh
gm hub install                                  # the hub gm up started, from now on at every login
gm hub install --team-listen 100.64.0.5:7421    # with the flags you'd give gm hub
```

## `gm node`

Connect this machine to a hub as a node that reports presence and load, and runs jobs.

```
gm node [OPTIONS] --token <TOKEN>
```

| Flag | Meaning |
|---|---|
| `--hub <HUB>` | Hub URL (env `GITTEM_HUB`, default `http://127.0.0.1:7420`) |
| `--token <TOKEN>` | Hub token (env `GITTEM_TOKEN`) |
| `--name <NAME>` | Node name (default: hostname) |
| `--kind <KIND>` | `laptop`, `desktop`, `server` or `cloud` (default: detected). Placement prefers `desktop` and `server`, then `cloud`, then `laptop`. |
| `--workdir <PATH>` | Run jobs in this checkout. Without it, jobs run in a snapshot synced from the hub. |
| `--label <LABEL>` | A label shown in the GUI; repeatable |

```sh
gm node --hub http://192.168.1.20:7420 --token <token> --kind desktop
gm node --token <token> --workdir ~/src/my-repo
```

## `gm tool`

```
gm tool
gm tool NAME [KEY=VALUE ...]
gm tool NAME '{"key": "value"}'
gm tool help name=NAME
```

Runs one of the [MCP server's tools](mcp.md) with the same code, and prints the same answer an agent gets. With no name it lists every tool, each with the commands that do the same, then the commands no tool offers and why. Values that read as JSON (numbers, `true`, lists) are taken as JSON; the rest as text.

```
$ gm tool find_references name=flush
$ gm tool conflicts paths=src/api
$ gm tool ci action=flaky flags='["--days", "14"]'
```

The command line and the MCP server offer the same things. Every MCP tool runs from here, and every command is an MCP tool or an action of one; the server runs a command it has no code of its own for (the `ci` tool's `flaky` action is `gm ci flaky`). The exceptions are commands for a person, not an agent: starting the hub, a node or the MCP server, `gm up`, secret values (`gm secrets get`, `set`, `unset`, `export`, `sync`), trust (`gm secrets trust`, `gm team invite`, `join`, `trust`, `remove`), and changing other tools' settings (`gm context install`, `gm worktree integrate`). A test keeps the two sides matched.

## `gm mcp`

Stdio MCP server exposing the hub to coding agents (Claude Code, Codex, ...). Tools: [MCP reference](mcp.md).

```
gm mcp [OPTIONS] --token <TOKEN>
```

| Flag | Meaning |
|---|---|
| `--hub <HUB>` | Hub URL (env `GITTEM_HUB`, default `http://127.0.0.1:7420`) |
| `--token <TOKEN>` | Hub token (env `GITTEM_TOKEN`) |
| `--tools <TOOLS>` | The tools listed to the agent (env `GITTEM_MCP_TOOLS`): `default`, `all`, or names separated by commas, such as `default,worktrees`. See [profiles](mcp.md#which-tools-an-agent-sees) |
| `--repo <PATH>` | The repository the agent works in. Default: the directory `gm mcp` runs in, or the client's MCP roots when it names them. Tools answer for the hub project that holds it ([`project`](mcp.md#common-parameter-project)) |

```sh
claude mcp add gittem -- gm mcp --hub http://127.0.0.1:7420 --token <token>
```

## `gm ci`

Why CI failed on this branch, a pull request or a run. For each failed job, it shows the failing tests with their assertions and the log lines around them, or the errors that stopped the job, and where the whole log is kept. It reads GitHub Actions through the hub. The same answer comes from the MCP tool [`ci_failure`](mcp.md#ci_failure).

```
gm ci [--branch B | --pr N | --run ID] [--project ID]
```

| Flag | Meaning |
|---|---|
| `--branch <B>` | Default: the branch checked out here |
| `--pr <N>` | A pull request, for its branch |
| `--run <ID>` | A GitHub Actions run id |

When no runner picked up a job, GitHub cancels it after about 15 minutes and marks the run as failed. If nothing else failed, `gm ci` says so, with the command that runs it again:

```
No runner picked up `shop (macos-latest)`. Nothing in the change failed. Run it again: `gh run rerun 51309020836 --failed`
```

`gm wait` prints the same under a `ci_failed` event.

### `gm ci report`

Where the time goes between push and merge. It covers the pull requests merged in the last `--days` (default 30, at most 90) and shows:
- how long they waited on CI: the time while at least one of their runs was going, over every commit pushed;
- how many runs each took, and how many PRs had a failed run before merging;
- runs that failed and then passed on a re-run of the same commit: flaky tests, not fixes;
- runs GitHub ended because no runner picked up a job, and which labels had none. They aren't counted as failures or flaky;
- PRs merged while their last commit's checks were still running, or after one had failed;
- how often the base branch moved while a PR waited (pushes that started runs on it), and the PRs that took it in: a new head that merges the base, or the same commit message pushed again after the base moved (a rebase), with the runs that started for them. A rebase that also changed the message isn't counted;
- the same by author, marking bots and the agent that wrote a PR when its branch or description says so (Claude Code, Codex, Copilot, Cursor, Devin);
- by workflow: runs, failures and median length;
- what the slowest PR runs waited on: their critical path through the jobs, and how much of the longest job went to setup (checkout, installs, caches).

```
gm ci report [--days N] [--json] [--project ID]
```

Every run in the period is read: GitHub lists 1,000 runs at most for one query, so a busy day is read in smaller windows. If even a quarter of an hour has more, the headline says the report is partial, with how many runs were read of how many GitHub counted. A PR none of whose runs were found has an unknown wait and run count, not 0, and the medians leave it out.

It reads GitHub Actions through the hub, with the hub's GitHub credentials, and the hub keeps the answer for 10 minutes. On 11 public repositories, two weeks took 7 s to read, or 2 minutes for one with about 10,000 runs in that time. The **CI wait** page in the GUI shows the same.

It was checked against a separate script that finds each PR's runs by branch and reads every run's jobs for its true end. On 67 PRs from three repositories, 66 matched to the minute and the run count. On the other one, a run failed before any job started and was closed when the PR merged 6.8 hours later. gittem counts it as ending when it started, and GitHub's run timing counts the 6.8 hours.

### `gm ci flaky`

Tests that failed in CI and then passed on a re-run of the same commit: flaky, not fixed. For each run in the last `--days` (default 30) that passed on a re-run after failing, it reads the failed attempt's failed jobs and finds the failing tests in their logs, as `gm ci` does. It lists each test with how many runs it failed, the jobs it failed in and the last failed attempt. Jobs that failed and then passed without a failing test in their log are listed by name.

```
gm ci flaky [--days N] [--json] [--project ID]
```

`gm ci`, the MCP tool `ci_failure` and the `ci_failed` event use the same list. When a failing test is on it, they add a line saying so, with how often it happened, so an agent re-runs the job before changing code for it. The list is read the first time a failure needs it, and kept for an hour.

### `gm ci quarantine`

Flaky tests that still run but don't block. They are listed in `gittem.toml`, each with an owner:

```toml
# gittem.toml
# as runners print it; a CI id ending with it matches
[[quarantine]]
test = "tests/test_net.py::test_retry"
owner = "@ana" # required
issue = "https://github.com/o/r/issues/123"
since = "2026-12-18"
why = "failed, then passed on a re-run of the same commit 4 times since 2026-12-04"
```

The list counts only as it is on the default branch (in CI: on the base commit), so a change can't quarantine its own failing test. Where it counts:

- `gm verify`: a test step where only quarantined tests failed, and nothing else such as a build, counts as passed, marked `!`, with each test's owner. A verified record keeps them in the step's `quarantined`.
- `gm ci quarantined --log FILE [--base SHA]`: in a CI job, exit 0 when every test the log says failed is quarantined, else 1. A log that names no failing test exits 1, because that failure can't be told apart from a real one. So does one where something else failed too: a package that didn't build, a test file that couldn't be loaded, a crash, or coverage under its limit.
- `gm ci`, `ci_failure` and `ci_failed` events: a line for each failing test that's quarantined, so an agent re-runs instead of changing code.

```yaml
      - id: tests
        run: pytest 2>&1 | tee test.log; exit ${PIPESTATUS[0]}
        continue-on-error: true
      - if: steps.tests.outcome == 'failure'
        run: gm ci quarantined --log test.log
```

```
gm ci quarantine [--days N] [--min N] [--write] [--project ID]
```

`gm ci quarantine` proposes entries for tests on the [CI flaky list](#gm-ci-flaky) that failed and then passed on a re-run at least `--min` times (default 2) and aren't quarantined yet. Each owner comes from CODEOWNERS, else from whoever changed the test's file most (`?` when neither is known). `--write` adds them to the working copy's file; they count once that change is on the default branch. It never opens issues: add one for each and review the owners.

### `gm ci verified`

In a GitHub Actions job of a pull request: whether a trusted, passing verified result covers this job, for exactly the tree CI checked out. It sets the step outputs `verified` (`true` or `false`) and `reason`, and writes the reason to the job summary. Later steps skip on it. It never fails the job: when anything is missing or doesn't match, the job runs as usual.

```
gm ci verified --job ${{ github.job }} [--matrix '${{ toJSON(matrix) }}'] [--workflow FILE] [--commit SHA] [--base SHA] [--remote NAME]
```

```yaml
jobs:
  test:
    runs-on: ubuntu-latest
    strategy: { matrix: { python: ["3.12", "3.13"] } }
    steps:
      - uses: actions/checkout@v4
      - id: gittem
        run: gm ci verified --job ${{ github.job }} --matrix '${{ toJSON(matrix) }}'
      - uses: actions/setup-python@v5
        if: steps.gittem.outputs.verified != 'true'
        with: { python-version: "${{ matrix.python }}" }
      - run: pytest
        if: steps.gittem.outputs.verified != 'true'
```

`gm` must be on the runner's `PATH`: install it in an earlier step. The default shallow checkout is enough, because `gm` fetches the base commit and the record itself.

A job counts as verified when all of this holds:

- **The record.** `refs/gittem/verified/<head>` exists on `origin` or the pull request's head repository (`gm verify --record --publish` pushes it), is for the pull request's head commit, and its signature checks out.
- **The trust.** The record was signed by a hub whose key is in `trusted_keys` in `gittem.toml` on the **base** commit, never on the change itself. A change that adds its own key isn't trusted until that line is on the base branch. `gm verified --key` prints the line to add, reviewed like any change.
- **The tree.** The tree CI checked out is the tree that was verified. For a pull request, CI checks out the merge with the base, so the branch must be up to date with the base. When the base moved since, the job runs.
- **The policy.** `gittem.toml` on the base commit lets pull requests into this branch skip verified jobs (see below).
- **The job.** The record holds this workflow's job with these matrix values. Every step that ran passed, or may fail. No check, test, build or run step was left out, except one carried over from an earlier verified commit or the same command passing in another job. Setup and CI-only steps don't count. A matrix copy that the verification didn't run (another Python version, another OS) runs in CI.

Test steps ran the tests the change reaches, as `gm verify` selects them. The full suite still belongs where a deploy is decided: on the default branch, or nightly. `GITTEM_VERIFIED=off` in the job's environment turns the check off, and removing the step restores CI as it was. Only `pull_request` runs are checked; for other events the output is `false`.

**Where skips happen.** `gittem.toml` on the base branch says which pull requests may skip verified jobs and where everything always runs. Like the keys, it's read from the base commit, so a change can't loosen it for itself:

```toml
# gittem.toml
[ci]
verified_skips = ["main"] # PRs into these branches may skip verified jobs (globs; unset: any)
full_suite = ["release/*"] # PRs into these never skip
```

Pushes never skip, so the full suite runs on every push to the default branch. A file that doesn't parse, such as one with a misspelled key, skips nothing. `gm ci escapes` shows what that full suite caught and the pull requests' checks didn't.

### `gm ci check`

Gaps in CI, before they let something through. It reads the workflow files and asks what they do with every tracked source file, not only with the ones a pull request happens to change. Nothing is sent to GitHub and no hub is needed.

```
gm ci check [--json] [--repo DIR]
```

```
$ gm ci check
4 workflows, 310 of 322 source files start a job that checks them: 2 to fix.

dead-filter
  .github/workflows/ci.yml:14: the filter `libs/parser/**` matches no tracked file: a folder that was renamed or removed, or a typo.

unchecked-files
  workers: a change to 12 source files in `workers/` starts no job that checks it (`workers/mail.py`, `workers/queue.py`, `workers/retry.py`, …).
```

| Rule | What it finds |
|---|---|
| `unchecked-files` | Source files whose change starts no job on a pull request that checks the code out and runs something, by folder. A job that only works out which others run doesn't count. |
| `dead-filter` | A pattern in `paths:`, `paths-ignore:`, `dorny/paths-filter` or `tj-actions/changed-files` that matches no tracked file. |
| `negated-filter` | A `!` pattern that does the opposite of what it says: in `dorny/paths-filter`, `!docs/**` matches everything outside `docs/` unless `predicate-quantifier: every` is set. And `paths:` with only `!` patterns, which never starts the workflow. |
| `injection` | A pull request's, issue's or comment's own text (title, body, branch name) as `${{ … }}` in a `run:` script, a composite action's or `actions/github-script`'s: whoever writes it runs commands in the job. |
| `never-runs` | A job that needs a job which is skipped each time its own condition holds, such as one for closed pull requests that needs a build skipped on close. |
| `weak-gate` | A last job that passes when another failed: it takes `skipped` for passed and doesn't need every job whose failure skips others, or it has no `if: always()`, so it is skipped itself, which counts as passed. |
| `missing-tool` | In a workflow no pull request or push starts: a step that uses a tool (`uv`, `pnpm`, `poetry`, `bun`, …) before anything installs it, on GitHub's own runners. |
| `actionlint/…`, `zizmor/…` | Where [actionlint](https://github.com/rhysd/actionlint) or [zizmor](https://github.com/zizmorcore/zizmor) is installed, its findings: actionlint's on untrusted text, patterns and `needs:`, and zizmor's warnings and errors. A problem they and gittem both find is listed once. |

When some files have jobs of their own and others are checked only by the jobs that run for every change (a linter, say), it says which folders those are. That can be right, and it's also what a new folder looks like when nobody added it to a filter.

What only CI can work out, such as a filter's list that a script puts together, is listed under "Not checked" and is neither a finding nor a pass. Conditions are read as in [`gm verify`](#gm-verify).

Exit code: `1` with something to fix, `2` when there was nothing it could check (no workflows, or none that can be read), else `0`.

Exceptions go in `gittem.toml`, each with a reason; one without a reason doesn't apply, and one that covers nothing any more is named:

```toml
# gittem.toml
[[ci.allow]]
rule = "unchecked-files"
path = "examples" # a glob over the finding's file or folder
reason = "built by hand before a release"

[[ci.allow]]
rule = "dead-filter"
about = "generated/**" # the job, pattern or expression, as --json has it
reason = "only on release branches"
```

### `gm ci escapes`

Failures CI found on the default branch that the merged pull request's own checks didn't. For each workflow that went from green to red on a push in the last `--days` (default 14), it finds the pull requests merged in between, reads the failed jobs' logs for the failing tests and says why the PR's checks missed it:

- the workflow didn't run on the PR (its triggers or path filters left it out), or ran only on an older commit of it;
- the failing job didn't run on the PR (a job that runs only on pushes, such as builds for every architecture);
- it merged while the workflow was running or failing;
- it passed on the PR, but commits landed on the base between the PR's last run and the merge, so the merged code never ran before it landed;
- it passed on the PR's own commit: flaky, or something outside the change.

```
gm ci escapes [--days N] [--json] [--project ID]
```

It reads every push run on the default branch in the period, and each suspect's runs from its branch, so a busy day of pull request runs can't hide breaks. If GitHub can't list them all, the headline says how many were read of how many.

A test that broke the default branch more than once in the period is marked, as is one on the `gm ci flaky` list. When a gittem verified result exists for the PR's head, it is named with what it ran: an escape there is what verification missed and the full suite caught. Each break also says how long the workflow stayed red. A failure right after another failure isn't a new break, and a run with a job no runner picked up counts as neither green nor red.

### `gm ci times`

Where CI runs' time goes. For each job: its time queued, in setup (checking out, setting up toolchains, installing, caches), running tests, and the rest. The jobs the run waited on are marked. Jobs that are shards of one job, such as `test (2/4)` or `unit (ubuntu, 3)`, are compared. When the slowest shard took a minute or more longer than an even split of the test time would, it says how much sooner the run would finish with one. Each shard keeps its own setup in that estimate. A shard whose setup took far longer than the others', at least twice the median and two minutes more, is named separately. That's a cache miss or a slow runner, and a split doesn't fix it. When setup is half of each shard or more, it says that more shards would add mostly setup.

```
gm ci times [--run ID] [--days N] [--json] [--project ID]
```

With `--run`, one run job by job. Without it, the slowest successful pull request runs of the last `--days` (default 14): up to three per workflow and twelve in all. For each shard group across them, it lists how many runs were uneven, the median saving, and the shard that was slowest most often. A shard that is the slowest in most runs holds tests that a split by count puts together. Splitting by recorded test times evens that out. Matrices of versions (`3.12`, `macos-14`) aren't shards and aren't compared.

## `gm wait`

Wait until something happens to a pull request or branch, then print it and exit. Run it as a background command and an agent is resumed when it exits. The wait is stored on the hub as a watch, so it survives hub restarts (`gm wait` retries until the hub is back), and what happened while the hub was down (checks that finished, a review, a merge, the base moving) fires once it is back.

It looks first at what has already happened: a pull request that already merged or closed, or CI that already finished on the commit checked out here (on the PR's last commit, or for a branch without a PR on its runs for that commit), answers at once. A review that was already given answers at once only when the wait isn't also for CI. The watch goes away when the wait ends, times out or is stopped (Ctrl-C, or the background command cancelled); a wait whose process was killed outright leaves a watch that expires a few minutes later.

```
gm wait [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--hub <HUB>` | Hub URL (env `GITTEM_HUB`) |
| `--token <TOKEN>` | Hub token (env `GITTEM_TOKEN`; default: `~/.gittem/hub.token`) |
| `--pr <N>` | Pull request number |
| `--branch <BRANCH>` | Branch (default: the one checked out here, when no `--pr`) |
| `--until <EVENTS>` | Comma-separated: `ready`, `merged`, `closed`, `reopened`, `ci`, `ci_failed`, `ci_passed`, `review`, `approved`, `changes_requested`, `conflict`, `base_moved`, `job_failed`, `job_succeeded`, `message`, `board`, `diagnostics`, `any` ([what each means](../guide/in-flight.md#watches)). `ci` means both CI events, `review` both review events, `ready` [ready to merge](#ready-to-merge) or what needs you first. Default `merged,closed,ci,review,conflict`. |
| `--project <ID>` | Project id (default: the one that holds the folder you are in; an error when none does) |
| `--timeout <SECONDS>` | Give up after this long and exit 124 (default 3600; 0 waits until it happens) |
| `--json` | Print the event as JSON |

Exit codes: `0` on the event, `2` when it was a failure (CI failed, changes requested, a conflict, not ready), `124` on `--timeout`.

```sh
gm wait --pr 123 --until ready                # ready to merge, or what needs you first
gm wait --pr 123 --until merged,ci            # prints e.g. "CI failed on feat/retry", the detail and the run URL
gm wait --until ci --timeout 1800 --json      # this branch's CI, at most 30 minutes
```


### Ready to merge

`--until ready` waits until the pull request is ready to merge as the repository defines it: CI passed on its last commit, the approval branch protection requires is given, the reviews the team waits for arrived, and every review thread is answered. It returns earlier, with exit code `2`, when something needs you first: CI failed, changes were requested, the branch conflicts with its base, it's a draft, or review threads wait for an answer, each listed with its file, line, author, first line and link. When it's already ready, or already blocked, it answers at once.

The definition is the `[ready]` section of [`gittem.toml`](#project-settings), read from the pull request's base branch on the remote, so a branch can't loosen it for itself. Without one: CI, the required approval, and threads answered.

- **Checks:** when branch protection requires some checks, only those count, and the others' failures are listed as not waited for. A cancelled check blocks only when it's required and didn't run again. Every check is read, up to 500; past that, GitHub's summary of them decides.
- **Reviewers** (bots or people): each says when it reviews at all (base branches, paths, drafts) and how long it takes at most (`within`, default 30 minutes from when the pull request was marked ready for review). A review that won't come, or didn't come in time, isn't waited for, and the answer says so. `claude[bot]` and `claude` are the same login: GitHub's two APIs write bots' logins differently.
- **Threads:** `answered` counts a thread once it's resolved, outdated, or someone other than whoever opened it replied last; `resolved` only once it's resolved. Threads the author opened don't count.
- **Rules about what a change comes with:** what an `error` rule of [`kind = "change_together"`](checks.md#what-a-change-brings-along) on the base branch still asks for is a blocker.
- **Look at:** what holds nothing up but is worth reading: the same from a `warn` rule, and [changes of the base's the merge would drop](#gm-base).
- **What GitHub says:** the answer ends with GitHub's own merge state and what it means for this pull request, since its merge button can allow what `ready` doesn't. `CLEAN`: everything branch protection asks for holds. `UNSTABLE`: GitHub would merge it with checks failing or running, because they aren't required. On a base that requires no checks, `ready` still counts every check, and the blocker says so: ``CI failed on `8ee4b86`: `lint`. GitHub would still merge it (`UNSTABLE`): `develop` requires no checks, so ready counts every check``. `BLOCKED`: a required check (named), an approving review or something else branch protection asks for is missing. `BEHIND`: the base must be merged in first, which is a blocker too. `DIRTY`: it conflicts. `UNKNOWN`: GitHub is still working it out after a push. In `--json` it is `github: { merge_state, can_merge, meaning }`.

```
$ gm wait --pr 18 --until ready
#18 isn't ready: 1 review thread to answer or resolve
  - `src/api/retry.py:40` (claude): Use the retry helper here. https://github.com/acme/app/pull/18#discussion_r1
- CI passed on `8ee4b86` (4 required checks)
- claude[bot] reviewed at 21:48 UTC
- not waited for: checks branch protection doesn't require: CodeQL failed
- GitHub says `UNSTABLE`: it would merge it: the required checks passed, and `CodeQL` failing or running aren't required
Ready means CI passed on the last commit, the approval GitHub requires, claude[bot]'s review and every review thread answered: `[ready]` in `gittem.toml` on `origin/develop`.
```

While it waits, the hub looks again whenever the pull request changes (a push, checks, a review, a comment), at the next review's deadline, and every 90 seconds at least. The MCP tool `wait_for` takes `events: ["ready"]` and answers the same; a `watch` with `ready` and `not_ready` events can wake an agent.
## `gm effects`

What agents did outside their repositories, each with the command that undoes it, newest first: what's still there and should probably go, then what lasts on purpose (pull requests, installs, images, cloud changes), then what has nothing to undo (a comment posted). Each entry names its agent and session.

```
gm effects [--all] [--session ID] [--project P] [--limit N] [--json]
gm effects --done ID
```

| Flag | Meaning |
|---|---|
| `--all` | Undone and handled ones too, with what closed each |
| `--session <ID>` | Only one agent session's; the eight characters the list shows are enough |
| `--done <ID>` | Mark one handled (`fx-…`); a hub watch (`w-…`) is removed and a job (`job-…`) cancelled |
| `--json` | The entries as JSON |

What's recorded:

- **From the agent's shell commands**, read by its [hooks](#gm-context) after each command: containers and compose stacks started detached, images downloaded, databases created and test data kept (`…KEEP…=1`), processes left in the background (`&`, `nohup`, `tmux`, `screen`), worktrees added, global installs (`npm -g`, `cargo install`, `brew`, `pipx`, `uv tool`, `go install`), cluster changes (`kubectl apply`/`create`, `helm install`, `kind`, `k3d`, `minikube`), pull requests, issues and releases opened, branches and tags pushed, deploys (Vercel) and cloud changes (AWS, gcloud, az, fly, terraform and others). The undo comes from the command and its output: the pull request's URL, the container's id, the pushed ref.
- **The hub's own**: watches and jobs an agent started that are still there. `gm wait` removes its own watch.

A later command that runs the undo closes the entry (`docker rm -f pg` closes `docker run -d --name pg …`, and so does `docker stop pg` when it ran with `--rm`). So does finding that it's gone: before listing, gittem asks Docker or Podman for the container, volume, network or image, looks for the worktree's folder, checks the local copy of the remote for a pushed branch, and asks a database's server for its databases, when that server is on this machine: gittem never connects to another one by itself. A pull request closes once it's merged or closed. When the engine or the server doesn't answer, or wasn't asked, the entry stays, under "Not known whether still there".

Commands inside others count (`URL=$(gh issue create …)`), and each `gh pr create` or `gh issue create` gets its own address from the output; one whose address isn't printed is listed without an undo. A loop over written-out names (`for n in a b; do …`) counts once for each. Variables a command line sets itself are filled in (`P=a.plist; launchctl load "$P"`). One set elsewhere is named as unknown, and the entry has no undo; the worktrees such a line makes are looked up in git.

A Postgres database (`createdb`, or `CREATE DATABASE` through `psql -c`) is undone on the server it was made on: the undo has the command's host, port, user, address and `PG…` variables, and the `docker exec` or `docker compose exec` it ran in, never a password. When the connection comes from somewhere the command doesn't show, such as a file it sources, there's no undo. A `dropdb` or a `DROP DATABASE` on the same server closes the entry.

When an agent stops, gittem lists what its session left that's usually only for a session (a container, a background server, a watch, a job), so the agent can undo what it doesn't need and tell you what stays. Each is listed once, and the rest is counted. With Claude Code, a stop with a command or a subagent still running isn't held: the agent isn't done.

```
$ gm effects
Still there:
- [w-2bf7a4db] hub watch `w-2bf7a4db` on `feat/retry` (ci_failed, merged): undo with `gm tool watch remove=w-2bf7a4db`
- [job-17bb7fda] job `job-17bb7fda` still running on build-box: `sleep 300`: undo with `gm tool run_job cancel=job-17bb7fda`
- [fx-466bdab9] left running in the background: `npm run dev`: undo with `kill 48213` (Claude Code, session 1f0c9a2e)

Made outside the repository, and can be undone:
- [fx-b302c4d3] opened pull request #42 (https://github.com/acme/app/pull/42): undo with `gh pr close https://github.com/acme/app/pull/42` (Claude Code, session 1f0c9a2e)
```

The ledger is kept in `hub-effects.json` in the hub's folder (the newest 2000). Same as the MCP [`effects`](mcp.md#effects) tool.

## `gm similar`

Issues and pull requests about the same thing as a text, the nearest first, and who is on an issue already ([guide](../guide/in-flight.md#the-same-work-twice)).

```
gm similar "<title, or what goes wrong>" [--body FILE] [--limit N] [--project P] [--json]
gm similar --number N
```

| Flag | Meaning |
|---|---|
| `--body <FILE>` | The description too (`-` reads stdin) |
| `--number <N>` | An issue or a pull request instead of a text; for an issue, also who is on it. `gm similar "#412"` is the same |
| `--limit <N>` | How many, 5 by default |
| `--json` | The answer of [`POST /api/similar`](api.md#similar-apisimilar) |

`near match` marks the one gittem would name to an agent unasked. The first question about a repository reads its issues from GitHub, which takes a few seconds, or about 20 for thousands. If GitHub can't be read at all, the command says why and ends with an error.

Same as the MCP [`similar`](mcp.md#similar) tool.

## `gm github`

What the hub uses of GitHub's request limits: what is left of each account's hourly limit, what the requests were for, and whether gittem is waiting because GitHub refused more. See [GitHub's request limits](../guide/ci.md#githubs-request-limits).

```
gm github [usage] [--json]
gm github connect [--owner NAME [--personal] [--host HOST]] [--extra]   make a GitHub App for the hub
gm github disconnect ID                                                  forget an app and delete its key
```

`connect` prints a link to open in a browser. The app is for the owner of the repository you run it in, or for `--owner` (`--personal`: a person, not an organization). `--extra` makes one more app for an owner that has one. See [give the hub a GitHub App](../guide/ci.md#give-the-hub-a-github-app).

```
$ gm github
your sign-in to github.com
  REST: 3,912 of 5,000 left this hour, starts over in 24 min
  GraphQL: 4,870 of 5,000 left this hour, starts over in 24 min
  since the hub started: 1,204 requests, 610 answered "not changed" (GitHub doesn't count those); 388 more reads needed no request
  requests for: CI report 731, pull requests, runs and issues 402, flaky tests 71
```

## `gm check`

Verify the enforced rules in `gittem.toml`. By default only files changed against the base are checked (committed since the merge-base, plus staged, unstaged and untracked files). File format: [checks.md](checks.md).

```
gm check [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--repo <PATH>` | Repository to check (default `.`) |
| `--base <REV>` | Base revision for the change (default: `base:` in the file, else [the base branch](#the-base-branch)) |
| `--all` | Check the whole tree instead of only the change |
| `--only <ID>` | Only the check with this id, e.g. [`credentials`](checks.md#credentials-in-a-change) |
| `--message-file <FILE>` | Check one commit message (`-` reads standard input) against the `commit_message` checks instead: the `commit-msg` git hook runs `gm check --message-file "$1"` |
| `--body-file <FILE>` | The pull request's description (`-` reads standard input), for rules that ask for a [section in it](checks.md#what-a-change-brings-along) |
| `--record <ID>` | Write today's violations of this check to `.gittem/known/ID.txt`, a count per file: from then on only new ones fail (see [known violations](checks.md#known-violations)). `contract-breaks`: accept the change's [breaks of contracts](checks.md#breaking-changes-to-contracts), against `--base` when it's given |
| `--shrink` | With `--record`: only lower counts that are too high, never raise one |
| `--json` | Print the report as JSON (same shape as `GET /api/checks`) |

Exit codes: `0` OK, `1` an `error` check failed, `2` the checks file is invalid.

```sh
gm check                       # the change vs main
gm check --base origin/main    # in CI on a branch
gm check --all --json          # whole tree
```

As a pre-commit hook (`.git/hooks/pre-commit`, then `chmod +x`):

```sh
#!/bin/sh
exec gm check --base HEAD
```

## `gm config`

```
gm config [--repo DIR] [--json]
gm config migrate [--nested] [--dry-run]
```

Shows which settings files there are: the repository's `gittem.toml` (at its root or in `.gittem/`) with its sections, and yours on this machine. It names what isn't used, with its line: a section or key gm doesn't know, a value that isn't allowed, and files of an older gittem that a new section replaced. Exits 1 when something is wrong with the files. The [configuration reference](config.md) lists every section and key.

`migrate` moves the files of an older gittem (`.gittem/project.yaml`, `.gittem/checks.yaml` and the rest) into `gittem.toml`, comments included, checks that the new file says the same, and deletes the old ones. A person running it also gets their own `~/.gittem/resources.yaml` and `build-cache.yaml` moved to `~/.config/gittem/gittem.toml`. Until then, gittem keeps reading the old files.

| Flag | Meaning |
|---|---|
| `--nested` | Write `.gittem/gittem.toml` instead of `gittem.toml` |
| `--dry-run` | Print the new file and change nothing |

## `gm tools`

The project's tools, per language and job: `typecheck`, `lint`, `format`, `test`, `coverage`.

```
gm tools [--repo <PATH>] [--json]
```

Each tool is chosen in this order:

1. **Configured:** `[tools]` in `gittem.toml` (see [project settings](#project-settings)).
2. **Detected:** a tool the repository already uses, from its config files and dependencies (`[tool.mypy]`, `eslint` in `package.json`, `pytest-cov`, ...).
3. **Default:** gittem's fast choice, for a language the repository is built in (it has the language's project file):

| Language | typecheck | lint | format | test | coverage |
|---|---|---|---|---|---|
| Python | ty | ruff | ruff format | pytest | pytest-cov |
| TypeScript / JavaScript | tsc | oxlint | oxfmt | vitest | vitest (v8) |
| Rust | cargo check | clippy | rustfmt | cargo test | cargo llvm-cov |
| C# | dotnet build | | dotnet format | dotnet test | coverlet |

A default test runner is not suggested for a folder that already uses another one (Playwright, Mocha, ...). Each tool runs in the folders that hold its project file (`pyproject.toml`, `package.json`, `Cargo.toml`, `.csproj`); a Cargo workspace is checked from its root.

Also supported when a project uses them: mypy, pyright, eslint, biome, prettier, jest.

```
$ gm tools
python      typecheck  ty            detected   .                        ok
python      lint       ruff          detected   .                        ok
typescript  lint       oxlint        detected   dashboard                missing: cd dashboard && pnpm install
…
```

## `gm diag`

Type-check and lint the change with the project's own tools, and show only the problems it introduced. The base commit (the merge-base with the default branch) is checked the same way, and a problem counts as new only if the base doesn't have it. Problems are matched by tool, rule, file, message and the line's text, not by line number, so code moved by an edit doesn't show up as new.

```
gm diag [--repo <PATH>] [--base <REV>] [--jobs typecheck,lint] [--json]
```

| Flag | Meaning |
|---|---|
| `--base <REV>` | Compare with this revision (default: the merge-base with [the base branch](#the-base-branch)); `none` shows every problem, new or not |
| `--jobs <LIST>` | Which jobs to run (default `typecheck,lint`) |
| `--json` | Print the full report |

Exit code `1` when the change introduced an error.

The base is checked once per commit, in a snapshot under `~/.gittem/base/`, and the result is cached. Teammates' hubs share these results through the [shared cache](#gm-cache), so a base one person checked isn't checked again by another. On a 22,000-file monorepo: 124 s for a cold base, 15 s with the base cached.

The hub does the same continuously for every worktree it watches, with type checkers kept running (`tsc --watch`, `ty --watch`). After an edit, the new report is ready in 2–3 s instead of minutes. Agents read it with the MCP tool [`diagnostics`](mcp.md#diagnostics).

## `gm generate`

```
gm generate [NAME…] [--all] [--check | --list] [--base REF] [--repo DIR] [--json]
gm generate --merges on|off
```

Runs the generators whose inputs the change touches, each after the ones that write what it reads. They come from [`gittem.toml`](config.md#generate) and from the configuration of common ones (buf, sqlc, GraphQL Code Generator, OpenAPI clients, Prisma).

```
$ gm generate
api-schema: python3 -m library.export_schema (the branch changes `api/library/books.py`)
api-client: openapi-typescript ../api/openapi.json -o src/api.ts (the branch changes `api/openapi.json`)
api-schema: wrote `api/openapi.json` in 0.4s
api-client: wrote `web/src/api.ts` in 0.8s
```

What each one read and wrote is recorded in the worktree's git folder, so it runs again only when one of them differs. One that hasn't run in this worktree runs when the branch changed its inputs or outputs since the base. `NAME` runs that one whatever its state, after those it needs; `--all` runs every one. A file it writes that isn't in its `outputs` is named. When one fails, those that read its outputs don't run.

`--list` shows each generator in order, with its command, inputs, outputs, whether it has to run and why, or why gittem can't run it.

**`--check`** changes nothing: it runs what the change needs, compares, puts every file back, and exits 1 naming the stale files and the generator:

```
$ gm generate --check
api-client: `web/src/api.ts` is out of date (the branch changes `api/openapi.json`). Run `gm generate` and commit what it writes.
```

[`gm verify`](#gm-verify) runs it when the change reaches a generator, unless a CI step does. Files git ignores are written but never out of date, since nobody commits them. A recognized generator whose program isn't installed is said not to have run, and doesn't fail the check; a declared one does. A generator that writes something different each time (a timestamp) is always out of date: make it stop.

**`--merges on`** makes conflicts in generated files resolve themselves, in this clone and its worktrees. When both sides of a merge or rebase changed an output, git keeps one side and goes on. Once the merge or rebase is done, `gm generate` writes the file from the merged inputs, stages it, and prints the command that commits it:

```
gm generate: regenerated `web/src/api.ts` from the merged inputs and staged it. Commit it: `git commit --amend --no-edit`
```

It is off until a person turns it on; an agent is refused. Nothing is committed to the repository: it writes a marked block in `.git/info/attributes`, the merge driver `gittem-generated` in the clone's git configuration, and a marked block in the `post-merge` and `post-rewrite` hooks, before what they already do. Where `core.hooksPath` sends hooks elsewhere, or a hook isn't a shell script, it prints the line to add. `--merges off` takes out what it wrote and nothing else. The list of files follows the generators each time `gm generate` runs.

What it doesn't do: a file one side deleted still conflicts, as does a conflict in the generator's inputs. After you resolve one of those and commit, git runs no `post-merge` hook: run `gm generate`. Until the generator has run, `gm generate` counts the file as stale and `gm check` fails on it. In a rebase, commits before the last keep one side's version. With recognized generators, only files that say they're generated are treated this way; the others merge as usual.

`gm check` reports a generated file [edited by hand](checks.md#generated-files). The MCP tool is [`generate`](mcp.md#tools-made-of-commands).

## `gm verify`

Runs what CI would run for this change, in this worktree, before the push. It reads the GitHub Actions workflows and keeps the jobs a pull request with this change would start. Those are workflows that run on pull requests or on pushes to any branch, and whose `paths` filters the change matches. With no changes against the base, there is nothing for CI to check, so it plans and runs nothing.

```
gm verify [--plan] [--base REF] [--all] [--setup] [--only check,test,build,run] [--job NAME] [--allow-side-effects] [--fail-fast] [--timeout SECS] [--since REV|auto] [--logs DIR] [--json]
gm verify --record [--publish] [--base REF] [--all] [--job NAME] [--timeout SECS] [--json]
```

Each step is one of these kinds:

| Kind | What happens |
|---|---|
| `check` | Lint, format and type checks (`ruff`, `mypy`, `cargo clippy`, `eslint`, `tsc`, `pre-commit`, …). They run as CI writes them. `pre-commit/action` runs on the changed files only. After CI's steps come the repository's own: the `kind = "command"` checks in [`gittem.toml`](checks.md) whose `paths` the change touches, its pre-commit hooks on the changed files when no workflow runs them (with `prek` when that's the one installed), and [`gm generate --check`](#gm-generate) when the change reaches a generator. |
| `test` | Narrowed to the tests the change reaches, as [`gm test --affected`](#gm-test) finds them. `pytest` gets the affected test files under the paths it was given, and coverage floors are dropped. `go test` gets the packages `gm test --affected` runs, `cargo test` and `cargo nextest` the affected crates, and `vitest` and `jest` the affected test files, including through a package script that runs one of them. `tox` and `nox` get the affected test files after `--` when their config passes `{posargs}` on, and `tox --installpkg` of another job's build is dropped, so tox builds the package itself. A step that reaches no affected test doesn't run; when part of the change couldn't be followed to its tests, the reason says so. Other runners run as written. When the change can affect every test (dependencies, test config), the step runs whole. |
| `build`, `run` | Run as written. |
| `setup` | Installs, checkouts, caches, toolchains and version managers (`nvm use`, `pnpm runtime set`). Left out: this worktree is assumed ready. `--setup` runs the install commands too. |
| `ci` | Steps that upload, use containers or need CI's own variables. Left out. |

**Side effects.** A step that reaches outside this checkout is left out unless `--allow-side-effects` is given: cloud CLIs (`aws`, `gcloud`, `az`, `cdk`, `terraform plan` and `apply`, `pulumi`, `kubectl`, `helm install`), deploys and publishes, secret pulls (`env pull`, `vault read`, `op run`, `vercel pull`), stopping processes (`pkill`, `killall`, `kill $(lsof …)`), `git push`, and `curl` requests that send data to another machine. The step's own script is read, and so are the repository's shell scripts, Makefile targets (with their prerequisites), package scripts, Python scripts, and the recipes and tasks of `just`, `mise` and `task` (with their dependencies, imports and includes) it runs, a few levels down. Nothing is run to find out. What can't be read, such as a recipe that isn't in the repository or a runner gittem doesn't know the files of (`rake`, `cargo xtask`, `nx`), stays in the plan with the line "not checked for side effects" and why. A Python script counts when it calls a cloud API (`boto3`) or sends data over HTTP. The steps after one with side effects in the same job are left out too, since they work on what it did. The plan lists each of these steps with what it does and where that was found. `side_effects` under `[verify]` in [gittem.toml](#project-settings) adds patterns of your own. `--record`, and the hub's runs for the MCP tool, never run them.

**Environment mismatch.** CI's Linux runners have GNU tools, and a Mac has BSD ones. A step that needs what this machine lacks is left out as an environment mismatch, not run to fail: `nproc` or `timeout` missing, `make --output-sync` (or `-O`, `--shuffle`) with make older than 4, `sed -i` without a suffix on BSD sed, `grep -P`, `date -d`, `stat -c` and `find -printf` without the GNU tools. A step that fails with one of their errors (`nproc: command not found`, `make: unrecognized option`, BSD sed's `invalid command code`) is reported the same way, and doesn't fail the verification.

A matrix runs one version of each toolchain: the newest, or `stable` Rust. Every value of the other axes runs, such as features, shards and packages. Copies of one command that differ only in OS or Python version run once: on this machine's OS, with a Python installed here. A job that runs on Windows doesn't run on macOS or Linux. Neither does a job with `services:` (unless `services = true` under `[verify]` is set and each service's port is open on this machine), a job whose matrix CI computes, or a step whose script needs a secret. Each is listed with the reason. The same command in the same place runs once. Local composite actions and reusable workflows are read through. `if:` conditions are evaluated as GitHub would for a push to an open pull request with no labels, from a branch of the repository (from a fork when the clone has an `upstream` remote other than `origin`). `github.repository` and its owner come from the `upstream` or `origin` remote, and secrets other than `GITHUB_TOKEN` are missing. Other events' payloads are empty, so a job that runs only on a schedule or a manual dispatch (`github.event.schedule == '…'`, `inputs.…`) is left out. Path filters that jobs compute are worked out from the changed files: the outputs of `dorny/paths-filter` (`filters:` inline or in a file, `predicate-quantifier`, change types) and `tj-actions/changed-files` (`any_changed`, `all_changed_files` and their kin, per group of `files_yaml`), and the job outputs made from them (`needs.changes.outputs.api == 'true'`, `fromJSON(...)`). A job a skipped job needs is skipped too, unless its condition calls `always()`, `failure()` or `cancelled()`, and then it sees that job's result as `skipped`. A step or job whose condition is false then is left out, and so is a workflow whose every job is. When the checkout is on the base branch itself, the change is taken to go up from a branch of its own, so workflows that run only on pushes to the base aren't started. What can't be known here, such as a script's outputs or a repository variable, counts as true: the job runs here and the plan says CI may skip it. `undecided_jobs = "skip"` under `[verify]` in [gittem.toml](#project-settings) leaves such jobs to CI instead. A step that uses another job's uploaded artifact, publishes or deploys is left out. Steps that only set variables for later steps (`>> $GITHUB_ENV`, `$GITHUB_PATH`) run, and what they set reaches the job's later steps. A `git diff --exit-code` after a formatter compares against the worktree as it was just before that step, so the change being verified doesn't fail it.

Steps run in the shell GitHub would use: `bash -e` when the workflow names none, `bash -eo pipefail` for `shell: bash`, and the options of a template such as `bash -eu {0}`. A step with `continue-on-error`, its own or its job's, doesn't fail the run when it fails. It's marked `!` and says so.

A failed step shows its failing tests and the lines that say why, as [`gm ci`](#gm-ci) shows a CI failure. Test outcomes are recorded for [flaky test](#flaky-tests) tracking. Steps that change files, such as formatters that write, are named at the end. `--plan` prints what would run and what's left out, without running anything. Steps run with the project's `.venv/bin` (or `venv/bin`) first on `PATH`, unless a virtualenv is active. `--logs DIR` keeps each step's output as `DIR/<step>.log`.

### Verified results

`gm verify --record` asks the hub to run the verification on the worktree's committed tree and to keep the result, signed with the hub's key. The worktree must have no uncommitted changes, so the result is bound to one commit and tree. The record holds the commit, the tree, the base it was compared with, every step that ran (command, result, time, failing tests, log), what was left out and why, the toolchain versions the commands used, and the machine (host, OS, architecture, gittem version, and the hub's public key). Results are kept in `~/.gittem/verified/`. When several agents verify at once, the hub runs a quarter of the cores' worth of verifications at a time (at least one; set `GITTEM_VERIFY_SLOTS` for the hub to change it), and the others wait their turn. A verification that waited says for how long.

Agents can start a verification, through the MCP tool `verify` or this command, but nothing lets them write or change a result. The signature shows which hub produced a result and that nobody edited it since. It doesn't stop a process running as the same OS user from reading the hub's key; that needs the hub to run as another user.

**A re-push runs only what changed.** `--since REV` builds on the kept result of an earlier commit. A test step that passed there runs only the tests the diff since that commit reaches. When nothing it tests changed, it's carried over and doesn't run, and the record names it under `carried`. Check, build and run steps, and test steps that failed or didn't run there, run as usual. `--since auto` uses the newest passing result of `HEAD` or one of the 30 commits before it, made of every job. After a rebase those commits are no longer the branch's history, so it then looks at the branch's reflog, which still has them. The diff is always from that commit itself, so the base's changes taken in by the rebase count as changed too. `--record` always does this, unless `--all` or `--job` is given.

`--publish` also posts the result to GitHub as the commit status `gittem/verified`, with the token `gh` or `GITHUB_TOKEN` gives. It also pushes the signed record to `origin` as `refs/gittem/verified/<commit>`, for CI to read ([`gm ci verified`](#gm-ci-verified)). The record names the machine (user, host name, OS, toolchain versions) and the commands that ran, so publishing shares them with everyone who can read the repository. Step logs stay on the machine. The exit code is 0 when every step passed, 1 when one failed, and 2 when the hub refused (uncommitted changes, a project it doesn't know, a verification already running in that worktree).

## `gm verified`

```
gm verified [REV] [--repo DIR] [--json]
gm verified --key
```

Shows the kept result for a commit (default `HEAD`): what ran, how it went, where and when, and whether the signature checks out. It also says whose key signed it: this hub, a teammate's hub (by its pinned key, see [`gm team`](#gm-team)), or a key this hub doesn't know. A record that was edited after it was signed, or whose tree doesn't match the commit, is reported as not matching. Exits 0 for a valid passing result, 1 for a failed or invalid one, and 2 when the commit has none.

`--key` prints this hub's public key as a line for `trusted_keys` in `gittem.toml`, the list of hubs CI trusts.

## `gm base`

```
gm base [REF] [--refresh] [--repo DIR] [--json]
```

How far this checkout's branch is behind its base, and whether to rebase now:

```
$ gm base
Branch `fix-retry` is 41 commits behind `origin/main` (the oldest one missing is 4 days old). Changed on both sides, so a rebase may conflict: `src/billing/retry.py`. Rebase now, while it's small: `git rebase origin/main`, then run the affected tests again.
  main: current
  develop: checked-out, 3 behind (checked out in /home/user/src/app-develop: `git pull --ff-only` there)
```

The base is [the base branch](#the-base-branch) every command uses: the important branch this one started from (of the default branch, `main`, `master`, `develop`, `dev` and `staging`), or on an important branch itself, its remote copy, with the command `git pull --rebase`. `REF` measures against another ref instead.

It advises a rebase when the branch is behind and one of these holds: it is 30 commits behind or more, the oldest commit it's missing is 3 days old or more, a file it changed (committed or not) also changed on the base, or the base changed the agents' instructions (`CLAUDE.md`, `AGENTS.md`, `.claude/rules` and the like). Then it lists those files, removed and added first, so an agent doesn't follow rules the team has since changed, and says how to read the current ones (`git show origin/main:<path>`). `branches:` in [project settings](#project-settings) changes the numbers. The [context hooks](../guide/agents.md#context-without-asking) tell an agent the same at the start of a session, and again during it when the base moves and it gets worse: another file changed on both sides, or another threshold crossed.

**Changes a merge would drop.** When the branch deletes a file, or rewrites at least half of it (10 lines or more), and the base changed that file after the branch started, `gm base` names the base's commits and asks:

```
$ gm base
Up to date with `origin/main`, 2 ahead.
`origin/main` changed `src/parse.py` after this branch started (62bd322a41 "fix: keep empty rows", merged here), and this branch deletes it. Is that change still needed somewhere?
```

git asks once, as a conflict, and whoever settles it by keeping the deletion hears nothing more: this still says so after the base is merged in. It is a question, not a failure, since the change often isn't needed any more. The branch starts at the parent of its oldest own commit, so a rebase starts it over. Renames are followed; files the base deleted too, lockfiles and generated files are left out. In a shallow clone it says it wasn't checked. The same question comes before an agent stops, in the [`conflicts`](mcp.md#conflicts) tool, in the [ready to merge](#ready-to-merge) answer and on the worktree's row in the GUI.

**Migrations in the same place.** When the branch adds a database migration where the base already has another, `gm base` says so, with the change to make:

```
$ gm base
Up to date with `origin/main`, 1 ahead.
`origin/main` already has an Alembic migration after `b2`: `db/versions/c3_isbn.py`; yours is `db/versions/d3_stock.py`. Git merges both without a conflict and leaves two heads, which fails when it's deployed. Once your branch has it (`git rebase origin/main`): in `db/versions/d3_stock.py`, set `down_revision = "c3"` (it is `"b2"`).
```

It keeps saying it after a rebase, until the migration is moved. [Parallel migrations](../guide/in-flight.md#parallel-migrations) lists the tools it reads and what it leaves alone.

Below the answer are the important branches and where each stands against the remote: `current`, `behind`, `checked-out` (behind, but in use), `ahead` (commits not pushed), `diverged`, `no-local` or `not-on-remote`.

`--refresh` fetches the important branches first and fast-forwards the local ones that are only behind and checked out nowhere. The hub does this for every project every 5 minutes: it fetches only those branches, with no tags and no prompt for credentials, updates only the remote's copies (`origin/main`), and moves a local branch only when it's checked out nowhere and has no commits of its own. A working tree is never touched. When the default branch moves, each worktree with a change of its own is told what the new commits mean for it ([base moves](../guide/in-flight.md#the-base-moved-does-it-matter)). `fetch: false` in `branches:`, or `GITTEM_FETCH=off`, turns the hub's fetching off; `--refresh` still fetches when asked.

`--json` prints `{branch, dropped, important}`: `dropped` has `base`, `files` (`path`, `how`, `now`, `lines_gone`, `lines`, `commits: {commit, subject, merged}`) and `not_checked`; `branch` has `base`, `behind`, `ahead`, `days`, `both_changed`, `instructions` (`[path, "added" | "changed" | "removed"]`), `rebase`, `why` and `command`.

## `gm test`

Run the tests a change affects. The change against the base (working tree included) is traced through the code index to the tests that use it, by symbol: a change inside one function reaches the users of that function, not everything that imports its file. Changes to dependencies or root test config (lockfiles, `pyproject.toml`, `package.json`, `Cargo.toml`, `go.mod`, pytest/tox config) run the full suite. A `conftest.py` selects the tests that use the fixtures the change reaches, and its whole folder only when a hook or an autouse fixture reaches it; the reason then names the changed code that does. When the selection covers every test file of the suite, the plan says so (`full_suite`) and the runner uses its own defaults. How selection works: [API reference](api.md#change-impact-apicodechanges).

Only files the runner collects are handed to it (pytest's `python_files`, a Playwright suite's `testMatch`); helpers and builders next to the tests carry the change on to the tests that use them. A JS package whose `test` script is one vitest or jest command gets just its selected test files. The plan says why each command runs (the reason chain of its most relevant test, `changed symbol → user → test`), estimates the size (test files and cases, against the suite, and how long they take at the time per test of the runs gittem recorded here, once a runner printed its time), and names the 5 most relevant tests with a command that runs just them, so you can run those now and leave the rest to CI. `--json` adds every test's reason chain. With `--rev`, a commit that isn't checked out is traced through its own tree, and the plan says so.

```
gm test --affected [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--affected` | Select only the affected tests. Required: it is the only mode; run a full suite with its own command. |
| `--repo <PATH>` | Repository to test (default `.`) |
| `--base <REV>` | Base revision (default: the merge-base with [the base branch](#the-base-branch)) |
| `--rev <REV>` | Select for this one commit (against its parent), or for a range `A..B` (what B changed since A), instead of the working tree |
| `--cmd <CMD>` | Command to run, with `{tests}` replaced by the selected paths, e.g. `"uv run pytest -n 8 {tests}"`. Default: `pytest`, `cargo test -p`, `pnpm --filter`, `go test` as fits. |
| `--depth <N>` | How many files to follow the change through, 1 to 6 (default: 2, and up to 5 while few tests are reached; see [the guide](../guide/tests.md)) |
| `--plan` | Print the plan, don't run it |
| `--json` | With `--plan`, print the plan as JSON |
| `--flaky` | List the tests known to be flaky here, and nothing else (`--json` for JSON) |

Exit code: the tests' own exit code; `0` when nothing is affected.

```sh
gm test --affected --plan
gm test --affected --cmd "uv run pytest -q {tests}"
gm test --flaky
```

### Flaky tests

gittem keeps which tests failed and which passed in each run. It reads them from the output of pytest, `go test` (plain or `-json`) and `cargo test`. Runs come from `gm test` and, through the [context hooks](../guide/agents.md#context-without-asking), from the test commands agents run themselves.

A test is flaky when it failed and passed on the same code. "The same code" means the same commit and the same content in every changed or untracked file. The files test runs write themselves, such as caches, bytecode and coverage data, don't count. Nothing is written to the repository.

A run shows a pass in one of two ways:
- it names the passing test: pytest with `-v` or `-rA`, `go test -v`, `cargo test`;
- or it implies the pass:
  - a pytest run reached its summary, nothing filtered it, its selection holds the test, and it doesn't list the test as failed. Filters are `-k`, `-m`, `-x`, `--lf`, `--deselect` and the like;
  - a `go test` package was reported `ok`, with no `-run`.

```
$ gm test --affected --cmd "pytest -q"
FAILED tests/test_a.py::test_flaky - AssertionError: unlucky run
gm test: Failing tests, against `origin/main` (from the base commit `16177ce`; `main` is the default branch: its copy on the remote):
gm test: - `tests/test_a.py::test_flaky`: flaky: on unchanged code it failed 2 times and passed 1 time (last failure just now)
```

The context hooks tell an agent the same in three places:
- before a test run, about the flaky tests in its selection;
- after the run, when a flaky test failed (with the other [labels](#gm-failures)), or passed right after failing on the same code;
- before an edit to a flaky test.

To run the same selection on another machine, use the MCP tool `run_job` with `affected: true`, or `POST /api/jobs` with `affected`.

## `gm deploy`

What a change ships in: the services, web apps, functions and jobs (the [deployables](../guide/codebase.md) gittem finds) whose code the change touches. Reads only; it deploys nothing. Beside `gm test --affected`, it answers what to redeploy or watch after the merge. A deployable is listed when:

- **changed**: the change edits a file it owns, such as its code, its Dockerfile or its manifest;
- **uses**: one of its files uses a symbol the change edits, traced as `gm test --affected` traces it (to `--depth`);
- **includes**: its build includes a local package the change edits, even when no call reaches it by name: a .NET `ProjectReference`, a `package.json` dependency on another package of the repository, or a Cargo `path` (or `workspace = true`) dependency.

Each line names up to 5 files that show why: `a.py ← lib/b.py` (the file of the deployable, then the changed file it uses), or `lib/b.cs (in lib)` (a changed file, then its package).

```
gm deploy --affected [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--affected` | List the deployables the change affects. Required: it is the only mode. |
| `--repo <PATH>` | Repository (default `.`) |
| `--base <REV>` | Base revision (default: the merge-base with [the base branch](#the-base-branch)) |
| `--rev <REV>` | For this one commit (against its parent), or a range `A..B`, instead of the working tree |
| `--depth <N>` | How far to follow dependents (default 2) |
| `--json` | Print the list as JSON: `id`, `name`, `kind`, `deploy`, `root`, `why`, `files`, `files_total` |

```
$ gm deploy --affected
1 changed file(s) vs `origin/main`.
The change ships in 2 deployables:
- api (service) at `services/api`: its build includes changed packages: lib/core/hashing.cs (in lib/core)
- worker (service) at `services/worker`: uses the changed code: services/worker/jobs.py ← lib/pricing.py
```

Also behind `GET /api/code/changes?deploys=true` and the MCP `detect_changes` tool's `deploys` flag.

## `gm failures`

Whether failing tests are your change's, before you debug them. Each failing test gets one label, from the first evidence that holds:

| Label | When |
|---|---|
| this machine (`environment`) | Its output says this machine lacks something the run needs: a service it connects to (`connection refused`), Docker, a free port, a program, Playwright's browsers, an environment variable, an installed package, or a GNU tool where this machine has BSD's |
| flaky (`flaky`) | It failed and passed on the same code here ([flaky tests](#flaky-tests)) or in CI ([`gm ci flaky`](#gm-ci-flaky)), or it's quarantined in `gittem.toml` |
| fails on the base too (`base`) | It failed on an unchanged checkout of the base commit (or the base branch's tip) here, or the base branch's newest CI run failed it, with that run. Never for a test whose name isn't on the base |
| this change's (`introduced`) | It passed on an unchanged checkout of the base commit here; or, from CI only, every run on the base commit passed. CI doesn't list the tests it passed, so that one assumes CI runs the test, and says so; `--baseline` checks it |
| not checked on the base yet (`unknown`) | Nothing says yet |

The base is what the change is measured against: [the base branch](#the-base-branch) and the commit the change started from. The base branch's CI is read from GitHub Actions: the newest finished run of each workflow on it, and the runs on that commit, with the tests each failed run failed on (as [`gm ci`](#gm-ci) reads them). It is kept for 10 minutes.

`--baseline` runs the tests nothing labels yet, and those only CI labels as this change's, on the base commit. They run in a snapshot of that commit under `~/.gittem/base`, outside your checkout, with the checkout's installed dependencies (`node_modules`, `.venv`) linked in and its editable Python installs pointed at the snapshot. The command is the one that failed them, narrowed to them for pytest, `go test`, `cargo test`, vitest and jest, and run whole otherwise. The run joins the repository's test runs, so the labels it gives stay for later sessions. A run that would see this change's code anyway is refused: a `node_modules` link into a workspace package the change edits, or a command that names this checkout's folder.

```
gm failures [TEST...] [--baseline] [--timeout SECS] [--offline] [--json] [--repo PATH]
```

| Flag | Meaning |
|---|---|
| `TEST...` | Test ids as the runner prints them. Default: the failures of the newest run on exactly this code (`gm test`, `gm verify`, or an agent's test command through the [context hooks](../guide/agents.md#context-without-asking)) |
| `--baseline` | First run the unlabelled failing tests on the base commit, and keep that run |
| `--timeout <SECS>` | With `--baseline`: stop the run after this long (default 600) |
| `--offline` | Don't read the base branch's CI |
| `--json` | The labels as JSON: `base`, `failures` (`test`, `label`, `why`, `url`) and `notes` |

```
$ gm failures --baseline
gm failures: running 2 tests on the base commit `16177ce` of `origin/main`, in a snapshot outside this checkout
Failing tests, against `origin/main` (from the base commit `16177ce`; `main` is the default branch: its copy on the remote):
- `tests/test_calc.py::test_add`: this change's: it passed on the base commit `16177ce` here just now
- `tests/test_calc.py::test_broken`: fails on the base too: it failed on the base commit `16177ce` here just now
- `tests/test_calc.py::test_db`: this machine: a service it connects to isn't reachable from this machine (a database, a cache or the network): `E ConnectionRefusedError: [Errno 61] Connection refused`
```

`gm test` prints the labels after a run with failures. The context hooks give them after an agent's own test command, and at session start they say when the base branch's CI is failing tests, with the run. `gm ci`, the MCP tool `ci_failure` and `ci_failed` events add a line for each failing test that the default branch's newest CI failed too. The MCP tool is [`failures`](mcp.md#tools-made-of-commands).

## `gm secrets`

The project's secrets, synced from its secret manager into an encrypted store on this machine. Set up with `[secrets]` in `gittem.toml`; see [the guide](../guide/secrets.md).

```
gm secrets import <FILE>... [--write]        propose a secrets policy from your script, .env.example or mapping
gm secrets sync [--stage <S>]... [--all]     fetch from the source (default: the default stage)
gm secrets sync --dry-run                    only list the names each stage would get: reads no value, writes nothing
gm secrets list [--stage <S>] [--json]       names per stage, never values
gm secrets log [--last <N>]                  who used which secrets, when
gm secrets get <NAME> [--stage <S>]          print one value (people only)
gm secrets set <NAME> [--stage <S>] < file   store a value only on this machine, kept across syncs (people only)
gm secrets unset <NAME> [--stage <S>]        remove such a value (people only)
gm secrets trust                             let agents use the working copy of the policy before it is merged (people only)
gm secrets approve [<ID>] [--refuse]         what agents asked for with `gm run --ask`; with an id, answer it (people only)
gm secrets export --out <FILE> [--stage <S>] write a 0600 env file for a program that only reads files (people only)
```

All take `--repo <PATH>` (default `.`).

`import` reads shell, Python, JavaScript and TypeScript scripts, JSON and YAML mappings of variables to secret names, and `.env.example` files. It reads only their text: it runs nothing, asks no secret manager, and refuses a `.env` file. The proposal goes to stdout, and what it couldn't work out to stderr; `--write` adds it to `gittem.toml`, unless that has one. See [Moving off `.env` files](../guide/secrets.md#moving-off-env-files).

```
$ gm secrets sync
✓ development: 412 secrets synced in 2.1s (skipped: 51 ci-only, 790 other stage, 38 someone else's)
Run commands with them: gm run -- <command>   (stored encrypted, key in the keychain)
```

When the source lists a secret but reading it fails, `sync` prints the source's error, keeps the value from the last sync that read it, with its date, and exits with 1. `list` shows such values too. A secret the source no longer lists goes. Of two secrets with the same name in a stage, the more specific is used: one person's own, then the stage's, then the shared one. `sync` and `sync --dry-run` name those left out.

## `gm run`

Run a command with the project's secrets as environment variables: the stage's set, or an app's set when run inside that app's folder. The exit code is the command's, or 128 plus the signal that ended it, as in a shell. SIGTERM, SIGINT, SIGHUP, SIGQUIT, SIGUSR1 and SIGUSR2 sent to gm reach the command, and gm waits for it to end. Only SIGKILL doesn't: gm can't pass that on.

```
gm run [--stage <S>] [--redact] [--ask <NAME>]... [--only <NAME>]... -- <command> [args...]
```

| Flag | Meaning |
|---|---|
| `--stage <S>` | Stage (default: `default_stage` in the policy) |
| `--redact` | Show each secret value in the output as `[secret:NAME]` (always on for agents, and in jobs, services and worktree setup steps, whose output is kept) |
| `--ask <NAME>` | For agents: also use this secret, which [needs a person's approval](../guide/secrets.md#ask-a-person-first). Waits up to 100 seconds for the answer. Repeat it or separate names with commas |
| `--only <NAME>` | Give the command this secret and no other. Fails, and runs nothing, when the command can't have it. Repeat it or separate names with commas |
| `--env-file [<PATH>]` | Also put the variables in a file only you can read, outside the repository, for programs that read only files. `GITTEM_ENV_FILE` says where it is, and `<PATH>` becomes a link to it. Both are removed when the command ends, also if gm is killed. Without a path, put `--` before the command. See [the guide](../guide/secrets.md#programs-that-only-read-a-file) |

For agents, `gm run` uses the policy as merged on the default branch. It refuses stages outside `agents.stages` and commands outside `agents.commands`, leaves out names matching `agents.deny`, and logs every use. The command also gets `GITTEM_SECRETS_STAGE`. A database under `secrets.agents.databases` is reached through gm, on a port of this machine. Names under `secrets.agents.proxy` hold a placeholder, and the command gets `HTTPS_PROXY` and certificate variables (`SSL_CERT_FILE`, `NODE_EXTRA_CA_CERTS` and others) for gm's [secrets proxy](../guide/secrets.md#protected-secrets-use-an-api-key-without-having-it).

## `gm ext`

The team's own tools, plugged into gittem as [extensions](../guide/extensions.md) in `.gittem/extensions/`.

```
gm ext new <ID> [--lang python|typescript] [--description <TEXT>]    a working extension to start from, with tests and a guide
gm ext list [--json]                         each extension: whether you trust it, what it may do, its tools
gm ext run <ID> [<TOOL>] [flags...]          call a tool, with flags from its JSON schema, or one JSON object
gm ext log [<ID>] [--last <N>] [--json]      who called which tool, when, and how it ended (never argument values)
gm ext validate [<ID or FOLDER>] [--json]    check a manifest: runs nothing. Default: every extension
gm ext trust <ID> [--merged] [--yes]         let it run as it is now; a change asks again (people only)
gm ext untrust <ID>                          no version of it runs any more (people only)
```

`list --json` has each extension's state, tools and what to do next; [`GET /api/extensions`](api.md#extensions-apiextensions) has everything. All take `--repo <PATH>` (default `.`), before the tool's flags for `run`. `run` without a tool prints the tools and their flags, `run <ID> <TOOL> --help` one tool's. `run <ID> <TOOL> … --json` prints MCP's whole result, and exits with 1 when the tool reports an error. `validate` exits with 1 when a manifest has a problem. `trust --merged` trusts the version on the default branch instead of this checkout's.

## `gm services`

This checkout's local services from `gittem.toml`, run by the hub with their secrets stage. See [the guide](../guide/local-services.md).

```
gm services [list] [--json]          what's declared and what's running
gm services start [NAME]...          start (dependencies first); no names: all
gm services stop [NAME]...           stop, with everything each started; no names: all
gm services restart [NAME]...
gm services logs NAME [-f] [-n N]    recent output (secret values shown as [secret:NAME]); -f follows
```

All take `--hub <URL>` (default `GITTEM_HUB` or `http://127.0.0.1:7420`) and `--token` (default `GITTEM_TOKEN` or `~/.gittem/hub.token`). The checkout is the one you are in.

```
$ gm services start dashboard
dashboard        starting http://localhost:3000  development secrets
$ gm services
api              ready     http://localhost:8000  development secrets
dashboard        ready     http://localhost:3000  development secrets
worker           stopped    development secrets
```

## `gm resources`

Software this machine runs for agents, such as the container engine: whether each runs, who started it, and which sessions use it. gittem starts one when an agent's command needs it, and stops what it started when no session has used it for a while. See [resources on demand](../guide/resources.md).

```
gm resources [list] [--json]          each resource, its state and its leases
gm resources need NAME [--wait SECS]  start it if it isn't running, and wait until it's ready (default 180 s)
gm resources start NAME               start it now; gittem stops it again when no session uses it
gm resources stop NAME                stop it now, whoever started it
gm resources memory [SETTING]         what the hub may use of this machine's memory, or set it
```

`memory` takes `auto`, a size (`2GB`) or a part of the machine's memory (`10%`), and counts from then on, without a restart. Only a person can change it; agents can read it. See [memory](../guide/system.md#memory).

`need` exits 0 once the resource is ready and 1 if it isn't ready within `--wait`. Agents run it when their hook refused a command because the engine was still starting.

```
$ gm resources
Docker (OrbStack) (`docker`): running, started by gittem 4 min ago. gittem starts it when a command needs it, and stops what it started when no session has used it for 15 min.
  - used by Claude Code session 5e1c0b2a in app, last 1 min ago
$ gm resources need docker
Docker (OrbStack) wasn't running, so gittem started it (2.1 s). gittem stops it again when no session has used it for 15 min.
```

## `gm worktree`

Make, set up, remove and restore worktrees (alias `gm wt`). See [the guide](../guide/worktrees.md).

```
gm worktree new BRANCH [--base REV] [--path DIR] [--by NAME] [--no-setup] [-q] [--json] [-x CMD]
gm worktree list [--json]                every worktree: branch, who made it, port offset
gm worktree rm TARGET... [-f] [-d] [--purge]
gm worktree restore [ID]                 no id: what's in the trash
gm worktree snapshots [--path DIR] [--json]   uncommitted work kept before it was thrown away
gm worktree back ID [--file PATH]... [--json]
gm worktree clean [--dry-run] [-d]       remove worktrees whose work has landed
gm worktree setup [PATH] [--by NAME]     set up a worktree another tool made (default: this folder)
gm worktree teardown [PATH]              teardown commands, and stop its local services
gm worktree template [status|build]
gm worktree mount                        mount worktrees again after a restart (macOS)
gm worktree integrate [claude|t3|orca|conductor|codex|cursor|grok] [--remove]
```

| Flag | Meaning |
|---|---|
| `new --base REV` | Start a new branch from this commit or branch (default: the remote's default branch). Ignored when the branch exists. |
| `new --path DIR` | Make it here instead of `<repo>.worktrees/<branch>` |
| `new --by NAME` | The tool or agent asking, shown in the GUI. Agents are recorded on their own. |
| `new --no-setup` | Skip the setup steps |
| `new -q` | Print only the path (for scripts and other tools) |
| `new -x CMD` | Then run `CMD` in the worktree, e.g. `-x claude` |
| `rm` targets | A branch, a worktree's folder name, or the path of its root. `.` is the worktree you're in. A folder inside a worktree doesn't name it, and when a name fits two worktrees `rm` lists both and removes neither. |
| `rm -f` | Even with uncommitted changes (they go to the trash with it) |
| `rm -d`, `clean -d` | Also delete the branch, when every commit on it is pushed or in the default branch |
| `rm --purge` | Delete at once instead of moving it to the trash |
| `snapshots --path DIR` | The snapshots of this checkout instead of the one you're in |
| `back ID` | Put the checkout you're in back as the snapshot has it: files, index, branch. The first characters of an id are enough. How it was until then becomes a snapshot, and `back` prints the command that undoes it. See [going back](../guide/worktrees.md#going-back). |
| `back --file PATH` | Only this file or folder (repeatable). The index and the branch stay. |

Progress goes to stderr; the path, and with `--json` the result, to stdout. `rm` stops the worktree's local services through the hub when one is running (`GITTEM_HUB`, `GITTEM_TOKEN` or `~/.gittem/hub.token`).

On macOS, in a repository of 10,000 files or more, each worktree is a mounted copy of the template's disk image; smaller ones copy folders. `GITTEM_WORKTREE_STORE=image` or `dir` (or `store` under `[worktrees]` in `gittem.toml`) picks one whatever the size; `GITTEM_IMAGE_SIZE` sets how big an image may grow (default `500G`; it only takes the space its files use). `GITTEM_SPARE=0` turns the ready copy off.

```
$ gm worktree new fix/retry
/src/app.worktrees/fix-retry  (fix/retry, copied from the template in 0.7s)
  configuration: working copy
  took the ready copy
  1 virtualenv(s) moved
  spare 0.0s, checkout 0.3s, relocate 0.1s, local files 0.1s, setup steps 0.1s
  local services run on their port + 10
$ gm worktree list
main                                     /src/app
fix/retry                                /src/app.worktrees/fix-retry  (by claude-code, ports +10)
$ gm worktree rm fix/retry -d
removed /src/app.worktrees/fix-retry (gm worktree restore fix-retry-1797452657308)
  branch deleted (restore recreates it)
$ gm worktree integrate
claude     on   /Users/me/.claude/settings.json
t3         off  /src/app/t3.json
orca       off  /src/app/orca.yaml
conductor  off  /src/app/conductor.json
codex      on   /src/app/.codex/environments/environment.toml
cursor     off  /src/app/.cursor/worktrees.json
```

Configuration: `gittem.toml` ([fields](../guide/worktrees.md#setup-steps)).

## `gm docs`

Architecture docs checked against the code ([guide](../guide/architecture-docs.md)).

```
gm docs [check|for] [--repo <PATH>]
```

| Subcommand | What it does |
|---|---|
| `check` (default) | Broken references to files, folders, commands and names in every architecture doc, and the services, apps and Lambdas no doc names. `--base <REF>`: only the references the change breaks and broken ones in docs it edits count. `--fix`: rewrite references to files the change renamed. `--json`. |
| `for <PATH>` | The docs that name a file or folder (or a folder holding it), with line numbers. `--json`. |

```sh
gm docs check
gm docs check --base main --fix
gm docs for src/app/services/ingest.py
```

## `gm changelog`

A semantic changelog: what the change does to the public surface, worked out from the code, and the entries that describe it ([guide](../guide/changelog.md)).

```
gm changelog [diff|check|add|pending|release] [--repo <PATH>]
```

| Subcommand | What it does |
|---|---|
| `diff` (default) | Public declarations, routes and migrations the change adds, removes or changes, and the version bump that asks for. `--base <REF>` (default: [the base branch](#the-base-branch)), `--rev <SHA>` for one commit against its parent, `--json`. Lists the first 40 changes, the biggest bumps first; `--all` lists every one. |
| `check` | Exit `1` when the change moves the public surface without an entry, or can break callers and no entry says whether it does; prints a draft entry. `--base`, `--all`, `--json`. |
| `add [TEXT]` | Write this branch's entry in `.gittem/changes/`. `-t/--type` (`added`, `changed`, `deprecated`, `removed`, `fixed`, `security`), `--breaking` or `--not-breaking`, `--scope`, `--id` (file name; default the branch). Without TEXT or `--type`, both come from the change. |
| `pending` | The entries waiting for a release and the version they ask for, and what the commits since the last release tag ask for (read as Conventional Commits). `--json`. |
| `release` | Fold the entries into `CHANGELOG.md` under the next version and delete them; set the version in the files under `files` under `[release]` (and Cargo.lock); keep the compare links current; print the commands to commit, tag and push it. `--version` to set it, `--dry-run` to change nothing, `--json`. See [Releases](../guide/changelog.md#releases). |

```sh
gm changelog
gm changelog check --base origin/main
gm changelog add -t fixed "Retries no longer double-charge a card."
gm changelog release --dry-run
```

## `gm coverage`

Test coverage, measured with the project's own coverage tool (see [`gm tools`](#gm-tools)) and kept per commit, so it can be followed over time.

```
gm coverage [--repo <PATH>] [--affected [--base <REV>]] [--history] [--json]
```

| Flag | Meaning |
|---|---|
| (none) | Run the whole suite under coverage and add the result to the history |
| `--affected` | Run only the tests the change affects (as `gm test --affected` selects them), and show which changed code lines none of them run |
| `--base <REV>` | With `--affected`: the base revision (default: the merge-base with [the base branch](#the-base-branch)) |
| `--history` | Print the history: one line per kept run, with the change from the previous full run |
| `--json` | Print the result as JSON |

```
$ gm coverage --affected
pytest-cov in .: ran (8412 ms, exit 0)
9.8% of 24517 lines in 186 files run by these tests

Your change: 10 of 20 changed code lines run by tests (50%)
  not run: src/app/services/orders/refunds.py:62-63,67,70,74,77,80,83,86,89
```

Only code lines count: a changed blank line or comment is not "uncovered". Reports are written to gittem's data folder (`~/.gittem/coverage/`), never into the repository.

**Following coverage over time.** Every run is kept, and the **Coverage** page in the GUI shows them: the trend of full runs, files with the most untested lines, and a **Check** for each checkout with changes. With `coverage = "track"` in `gittem.toml`, the hub also runs the whole suite under coverage each time the default branch moves, when the main checkout is at that commit and has no changes. It is off by default because a full suite can be slow or need services. `gm coverage --history` and `GET /api/coverage` show the result:

```
$ gm coverage --history
2026-12-16 07:33  7ae3d33f6  affected   77.8%         7 of 9 lines (uncommitted changes)
2026-12-16 07:36  42897f418  full       77.8%         7 of 9 lines
```

Rust needs `cargo install cargo-llvm-cov` and LLVM tools matching rustc (`rustup component add llvm-tools-preview`, or set `LLVM_COV` and `LLVM_PROFDATA` to an LLVM of the same major version).

## `gm deps`

Every package the lockfiles pin, with licenses, the license check against the project license and `[licenses]` in `gittem.toml`, and (online) release dates, latest versions and known vulnerabilities. Only public-registry packages are looked up. See the [Dependencies guide](../guide/codebase.md#dependencies).

```
gm deps [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--repo <PATH>` | Repository (default `.`) |
| `--offline` | Don't look anything up online (always so with `GITTEM_OFFLINE=1`) |
| `--check` | Exit 1 on license errors (and with `--fail-on`, on vulnerabilities): for CI |
| `--fail-on <SEVERITY>` | Also exit 1 on vulnerabilities of this severity or worse (`critical`, `high`, `moderate` or `medium`, `low`), on ones whose severity isn't known, and when packages weren't looked up (offline, or a lookup failed). Implies `--check`. |
| `--json` | Print the inventory as JSON |

```sh
gm deps --check --fail-on high     # CI gate
```

## `gm sbom`

Write a software bill of materials for the repository's dependencies.

```
gm sbom [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--repo <PATH>` | Repository (default `.`) |
| `--format <FORMAT>` | `cyclonedx` (1.6 JSON, default) or `spdx` (2.3 JSON) |
| `-o, --out <FILE>` | Output file (default: stdout) |
| `--offline` | Don't look up licenses, repos and vulnerabilities online |

```sh
gm sbom --format spdx -o sbom.spdx.json
```

## `gm design`

The project's design system: tokens, components and variants. Writes a DESIGN.md for agents and serves a live component gallery. See the [Design system guide](../guide/codebase.md#design-system).

```
gm design [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--repo <PATH>` | Repository (default `.`) |
| `--write` | Write `DESIGN.md` into the repo and print checks that enforce it. Refuses to overwrite a `DESIGN.md` that gittem didn't generate. |
| `--check` | Exit 1 when `DESIGN.md` isn't what `--write` would write now, and print the lines that differ: for CI |
| `--preview <APP>` | Serve the live component gallery of this app folder (e.g. `web`) with the app's own Vite |
| `--port <PORT>` | Port for `--preview` (default 7430) |
| `--json` | Print the design system as JSON |

```sh
gm design                    # one line per UI app: framework, components, tokens
gm design --write            # DESIGN.md + suggested checks
gm design --preview web      # http://127.0.0.1:7430/
```

## `gm team`

Your team of hubs ([guide](../guide/team.md)). `--hub` and `--token` work as for `gm wait`; the token defaults to `~/.gittem/hub.token`.

| Subcommand | Does |
|---|---|
| `gm team status` | You, your team address, each teammate (online, trusted for builds) and their in-flight work |
| `gm team invite` | A one-time invite, valid for 24 hours. Needs `--team-listen` on the hub |
| `gm team join <invite>` | Pair with the inviter's hub, then get introduced to the rest of the team |
| `gm team trust <name> [--off]` | Use (or stop using) a teammate's build outputs from the shared cache |
| `gm team remove <name>` | Unpair this hub from a teammate's. When two share a name, use the key `gm team status` and the error show |

```sh
gm team invite
gm team join 'gittem-invite:http://100.101.102.103:7421#8c1f…'
gm team trust Maya
```

## `gm inbox`

What needs you, over all projects, most urgent first ([the inbox](../guide/inbox.md)), then messages from teammates and their agents, for you or for the branch checked out here. An agent sees only the items about the branch checked out where it runs.

| Command | What it does |
|---|---|
| `gm inbox [--json]` | What needs you, then the messages |
| `gm inbox list [--state open\|snoozed\|done\|all] [--project <id>] [--json]` | Only what needs you |
| `gm inbox done <id>…` | Mark items done. One comes back when there is news about it |
| `gm inbox snooze <id>… [--for 4h]` | Hide items for a while: `30m`, `4h`, `1d` (the default) or `2w`, at most 30 days |
| `gm inbox reopen <id>…` | Take back `done` or `snooze` |

`done`, `snooze` and `reopen` are for people: they refuse to run for an agent. `*` marks an unread item. A waiting secret is answered with `gm secrets approve <id>`, and can't be marked done or snoozed.

### Messages

Each message's line starts with its id. One from a hub on this machine (a test or a demo, not a colleague) or from a demo hub says so. Reading changes nothing: a message stays unread until it's acknowledged.

| Flag | Meaning |
|---|---|
| `--pending` | Print only unread messages, to stderr, and exit 2 when there are any (0 when none). Made for agent hooks |
| `--ack [<id>…]` | Mark every message shown read, or only the ones named. The hub records who acknowledged what (the agent and branch) |
| `--all` | Every team message, not just ones for you |

As a Claude Code Stop hook, it shows new messages to an agent before it stops:

```json
{ "hooks": { "Stop": [ { "hooks": [ { "type": "command", "command": "gm inbox --pending --ack" } ] } ] } }
```

Same as the MCP [`inbox`](mcp.md#inbox) tool, without `done`, `snooze` and `reopen`.

## `gm feedback`

Say what in gittem was wrong, missing or not relevant, and work through what was said ([guide](../guide/feedback.md)). Agents and people both can.

| Command | What it does |
|---|---|
| `gm feedback bug <text>` | gittem did something wrong |
| `gm feedback request <text>` | Something is missing |
| `gm feedback irrelevant <text>` | Context, a search result or a notice didn't help. That item isn't given to this session again |
| `gm feedback wrong <text>` | gittem said something that isn't true |
| `gm feedback helpful <text>` | Something gittem said helped |
| `gm feedback list [--state open\|done\|all] [--project <id>] [--all]` | The reports, and what was said of each kind of context. An agent sees its own project's, 20 at a time; `--all` shows every project's |
| `gm feedback done <id>…` | Mark reports done. One opens again when it is reported again |
| `gm feedback reopen <id>…` | Take back `done` |
| `gm feedback issue <id> [--dry-run]` | Show a report as a GitHub issue, then open GitHub's page for a new issue with that text, for you to submit. For people: it refuses to run for an agent. `--dry-run` only shows the text and the link |

| Flag | Meaning |
|---|---|
| `--about <what>` | What a report is about: a tool, a command, a kind of context item, or part of its reason or path. Without it, `irrelevant`, `wrong` and `helpful` are about the last thing the session was given |
| `--json` | JSON output |

```sh
$ gm feedback irrelevant "about fines, not loans"
Noted about `docs:src/loans.py`. This session won't get it again.
```

Same as the MCP [`feedback`](mcp.md#feedback) tool, without `issue`.

## `gm send`

Message teammates or their agents. The message is signed by your hub and shows which agent and branch sent it. Same as the MCP [`send_message`](mcp.md#send_message) tool.

```sh
gm send "The migration is in; rebase before you touch the schema"
gm send --to user:maya "Can you look at the flaky upload test?"
gm send --to branch:fix-retry --re 5f3c19a2-14 "Done, it's on main"
echo "long text" | gm send -
```

| Flag | Meaning |
|---|---|
| `--to` | `all` (the default), `user:<name>` (a person and all their agents) or `branch:<name>` (the agent on that branch, in a worktree on this machine or on a teammate's) |
| `--re <id>` | Reply in the thread of this message (its id, from `gm inbox`) |
| `--project` | The project, when the hub serves several |

## `gm cache`

The shared cache ([guide](../guide/team.md#shared-cache)).

```
gm cache run --inputs <paths> --outputs <paths> [--env <names>] -- <command>
gm cache stats
gm cache builds [--json]
gm cache on [sccache|ccache] [--size 5G]
gm cache off [sccache|ccache]
gm cache env
```

`run` restores the outputs if this exact work was cached, by you or by a teammate whose builds you trust. Otherwise it runs the command and caches the outputs after a successful run.

- **The key covers:** the command and the folder it runs in, the OS and CPU, the tool's `--version`, the listed environment variables, and the content of every input file (gitignored files are left out). Absolute paths aren't part of it.
- **Exit code:** the command's own; 0 on a cache hit.

| Flag | Meaning |
|---|---|
| `--inputs` | Files, folders or globs (comma-separated, relative to the repo root) whose content decides the result |
| `--outputs` | Files or folders the command produces |
| `--env` | Environment variables that change the result |

```sh
gm cache run --inputs Cargo.toml,Cargo.lock,crates --outputs target/release/gm -- cargo build --release
# gm cache: restored 1 output file(s), 28.0 MB, from Maya's hub in 0.09 s (it took 79.9 s to run); skipped `cargo build --release`
```

### Compile caches

`builds`, `on`, `off` and `env` are about the caches worktrees on this machine share ([guide](../guide/build-caches.md)). They need no hub.

| Command | What it does |
|---|---|
| `builds` | The compile and package caches of this repository's tools: which are on and shared between worktrees, size, hits and time saved, and how to turn on the others |
| `on` | Use sccache (Rust) or ccache (C and C++ with CMake) for commands gittem runs, in every repository. Without a name, those this repository can use. The tool has to be installed. `--size`: the most each cache may take, a whole number with K, M, G or T (default `5G`) |
| `off` | Turn them off for you, whatever a repository says. The files stay |
| `env` | Print the variables for a shell: `eval "$(gm cache env)"` |

```
$ gm cache builds
sccache (Rust) (compiled crates): on. Commands gittem runs use it. In a shell: `eval "$(gm cache env)"`.
  13 hits, 13 misses (50 %), about 10.1 s of compiling saved, 9 MB of at most 5.0 GB on disk
```

## `gm context`

The [context engine](../guide/agents.md#context-without-asking) from a shell: install the hooks, see what an agent would be told, and what agents were told.

```
gm context install [claude|codex|gemini] [--project] [--remove]
gm context check [PATH] [--all] [--json]
gm context show <MOMENT> [--path FILE] [--prompt TEXT] [--command CMD] [--output TEXT] [--json]
gm context ledger [--session ID] [--limit N] [--json]
gm context hook [--agent codex|gemini]   # what the hooks run
```

`gm context check` finds setup that has silently stopped working, and says how to fix each part. It needs no hub, and exits 1 when it finds something, so CI can run it:

- a rule file limited to paths that no file has, so it never loads;
- a setting its agent ignores: `globs:` in `.claude/rules`, `paths:` in a Cursor rule, front matter that isn't valid YAML;
- an `AGENTS.md` that Claude Code doesn't read, because a `CLAUDE.md` in its folder or above doesn't import it;
- commit hooks (pre-commit, lefthook, husky) that don't run in this checkout: `core.hooksPath` names a missing folder or one without them, they were never installed, or the installed hook needs a program that is gone.

gittem doesn't change git's configuration or the files itself. `--all` adds every other finding about the agent instructions ([Agent context](../guide/health.md#agent-context)).

| Command | What it does |
|---|---|
| `install` | Adds the hooks to the agent's settings: Claude Code's `~/.claude/settings.json`, Codex's `~/.codex/hooks.json` (`$CODEX_HOME`) or Gemini CLI's `~/.gemini/settings.json`; the repository's `.claude/settings.json`, `.codex/hooks.json` or `.gemini/settings.json` with `--project`. Moments: session start, after a compaction, prompt, before reading or editing a file, after an edit, before and after a test command, after a command that fails, and before stopping. Running it again doesn't add them twice, and brings an older install up to date. `--remove` takes out only gittem's |
| `check` | Rules that never load and commit hooks that don't run, with the fix for each. Exits 1 when it finds any |
| `show` | What an agent would be given at a moment: `session-start`, `compacted`, `prompt`, `read`, `edit`, `edited`, `failed`. Shows everything, even what a session was already given. `--prompt -` and `--output -` read stdin. What's left before stopping depends on what a session edited, so `stop` has nothing to show; the ledger has the stops sessions were held at |
| `ledger` | What agents were told, latest last: the moment, the items, their size and the hub's time |
| `hook` | Reads the hook's JSON on stdin and prints the answer in the agent's format (Claude Code's unless `--agent`). It finds the symbols an edit touches in the agent's own copy of the file. With no hub, or a slow one, it prints nothing and exits 0, so it never stops the agent |

Before stopping, the hook holds the agent back once with what's left: failing enforced rules, a changelog entry the change needs, doc references it broke. Before an edit to a file whose header says it's generated and not to be edited, it refuses the edit and says to change what it's generated from.

```
$ gm context show edit --path src/app.py
gittem context (each item says why it's here):
- `src/app.py` is imported directly by 1 file: `test_app.py` [you're editing this file]
- 1 enforced rule covers `src/app.py`: `no-print` (error): No print() in app code; use the logger [`gm check` enforces these in CI]
- One doc names `src/app.py`: `docs/architecture/overview.md` (line 3) [these docs describe this file; keep them true if you change what they say]
```

## `gm notes`

[Notes](../guide/agents.md#notes) anchored in the code, in `.gittem/notes/`.

```
gm notes add <ANCHOR> -m TEXT [--kind KIND] [--watch body|surface|none] [--dry-run] [--broad]
gm notes list [PATH] [--json]
gm notes check [--fix] [--json]
gm notes verify <ID>
gm notes to-check <ID> [--write] [--json]
gm notes import [--from sgx|serena|adr|reverts|incidents] [DIR] [--dry-run]
```

| Command | What it does |
|---|---|
| `add` | Writes a note. ANCHOR is `.`, a folder, a file, `path#Class.method`, `path:LINE` for the block or function at that line, or a [pattern](../guide/context.md#notes-on-patterns) for every place it matches: `code: … in GLOB`, `text: …`, `regex: …`; or [something the system is made of](../guide/context.md#notes-on-tables-routes-and-packages): `table:`, `route:`, `graphql:`, `unit:`, `dep:` or `env:` and its name. `--dry-run` shows where it would be and writes nothing. A pattern that matches nothing is refused unless KIND is `rule`, and one in more than 200 files without `--broad`. KIND is `decision`, `rule`, `gotcha` (the default), `concept`, `question` or `lesson`. Run by an agent, the note is `proposed` |
| `list` | The notes for a file or folder (on it, holding it, inside it), or all, each with its state |
| `check` | Every note against the code: current, moved, needs a look, or orphaned. Exits 1 when one needs a look or is orphaned. `--fix` updates the anchors of moved notes. Also names lessons with the same cause |
| `verify` | Records that a note still holds for the code as it is now, at its new place if it moved. A person running it also accepts a proposed note |
| `to-check` | Drafts the [check](checks.md) that enforces a note on a pattern, runs it once and says what breaks it today. ID is the note's id or its anchor. `--write` adds it to `gittem.toml` with `enabled = false`, for a person to [turn on in a reviewed change](../guide/context.md#from-a-note-to-a-check). Refused for a note that has a check already, or isn't on a pattern |
| `import` | Brings in notes written for other tools: sgx's `.sgx/notes/` (with their anchors, minus retired notes), Serena's `.serena/memories/` (for the whole repository) and architecture decision records in `docs/adr/`, `docs/decisions/` and the like (title and decision, pointing to the record, minus superseded, deprecated and rejected ones). Each note keeps its source in `from:`, so importing again skips it, and the originals are left as they are. An anchor that no longer resolves goes to its file, its folder or the repository, and is listed. Run by an agent, or from a note the other tool hadn't accepted, the note is `proposed`. `--from reverts` instead proposes a `lesson` for each revert of code in the last year of history, anchored to the functions it changed (code before tests), with the change it undid, its date, author and reason; reverts of tests alone are skipped. `--from incidents` proposes a `lesson` for each incident write-up in DIR, or in `docs/postmortems/`, `docs/incidents/` and the like: [how it reads them](../guide/context.md#lessons-from-incidents) |

```
$ gm notes check
moved        src/batch.py#Batcher.flush > for[0] → src/batching.py#Batcher.flush > for[0]  (followed git's rename)
moved        src/app.py#helper → src/app.py#make_pure  (renamed to `make_pure`, unchanged)
needs a look src/  (the public surface of the files in it changed)
4 notes: 1 current, 2 moved, 1 need a look, 0 orphaned
```

Run on sgx's own repository, `import` brings its 19 live notes across with their anchors, and all 19 check as current; its 11 retired notes are skipped:

```
$ gm notes import --from sgx
.gittem/notes/parse-parsefile-never-throws.md: on `src/parse/parse.ts#parseFile`, from sgx:.sgx/notes/parsefile-never-throws.md
…
Imported 19
```

## `gm explore`

Find the code for a question or an issue: files ranked best first, each with its best-matching functions and why it's there. It is the [`explore`](mcp.md#explore) MCP tool without a hub: the repository is indexed in-process, from the parse cache when there is one.

```
gm explore [OPTIONS] <TEXT>     # TEXT `-` reads it from stdin, e.g. a pasted issue
```

| Flag | Meaning |
|---|---|
| `--repo <PATH>` | The repository (default `.`) |
| `--limit <N>` | Files to show (default 10) |
| `--budget <N>` | Also print the best symbols' code, up to N characters |
| `--tests` | Rank test files like code (by default they come after it) |
| `--json` | The files, scores, reasons, symbols and confidence as JSON |

When nothing stands out, the first line says so (`low confidence: …`) and what to try instead. How files are ranked is under the [`explore`](mcp.md#explore) MCP tool; `[explore]` in the [project settings](#project-settings) tells it your apps and test helpers when it can't.

```
$ gm explore --limit 2 "cache plugin: last-failed mode runs every test when the failed file was deleted"
1.634   src/_pytest/cacheprovider.py
          301:305 def get_last_failed_paths(self) -> Set[Path]
          282:387 class LFPlugin
          196:206 def _ensure_supporting_files(self) -> None
          (words: last, cache, failed, runs, plugin, file)
1.356   src/_pytest/pathlib.py
          264:289 def maybe_delete_a_numbered_dir(path: Path) -> None
          …
```

## `gm index`

Index a repository locally (without a hub) and print a summary as JSON.

```
gm index [OPTIONS] [PATH]       # PATH defaults to .
```

| Flag | Meaning |
|---|---|
| `--find <NAME>` | Also search for a symbol (top 10 matches) |
| `--contracts` | Print cross-language contracts: API providers and their consumers in other languages |
| `--services` | Print the system topology: services, apps, lambdas, jobs, infrastructure and their links |

Lambdas come from handler code and from where they are declared: `serverless.yml`, SAM and CloudFormation templates, CDK stacks (TypeScript and Python) and Terraform, each with the names it gives them. `[[topology.deployables]]` in the [project settings](#project-settings) adds the ones none of these describe.

```sh
gm index --find create_job
gm index ~/src/monorepo --services
```

## Project settings

Settings for these commands, kept in the repository so the whole team shares them. `gm up` and `gm onboard` write the file; edit it freely.

```toml
# gittem.toml
diagnostics = "off" # don't type-check and lint worktrees automatically after edits
coverage = "track" # run the full suite under coverage each time the default branch moves

# the tools per language and job (gm tools); `off` turns one off
[tools.python]
typecheck = "ty" # or mypy, pyright
lint = "ruff"
format = "ruff-format"
test = "pytest"
coverage = "pytest-cov"

[tools.typescript]
lint = "off"

# the base of a change, gm base, and the hub keeping branches current
[branches]
default = "develop" # the default branch (default: the remote's HEAD, else main, master, develop or trunk)
# besides the default branch (default: main, master, develop, dev, staging)
keep_current = ["develop", "release"]
fetch = true # the hub fetches them (false: never)
every = 300 # seconds between fetches
rebase_after_commits = 30
rebase_after_days = 3
# agent instructions to compare with the base (default: CLAUDE.md, AGENTS.md and GEMINI.md anywhere, .claude/rules, skills, agents and commands, .cursor/rules, Copilot's)
instructions = ["CLAUDE.md", "docs/agents"]

# what the context engine tells agents (gm context)
[context]
# hints about the code a prompt or a search names: default, exact (only
# names written as code on purpose, defined once) or off
hints = "default"
# teammates' messages agents are told about: team (hubs on other
# machines), all (also a hub on this machine or a demo, labelled) or off
messages = "team"
# before a file is read or edited, this repository's rule files for it
# (.claude/rules with paths:, nested CLAUDE.md and AGENTS.md, ...)
agent_rules = true
# who is on an issue already, and the issue or pull request like the one
# about to be opened
similar = true

# gm test --affected, detect_changes
[test]
# what pytest collects (default: pytest's own config, else test_*.py, *_test.py and tests.py)
python_files = ["test_*.py", "check_*.py"]
# test code that is never a test itself: it carries a change to the tests using it
infrastructure = ["tests/support/**"]
# not your code: a change there needs no suite of its own (build folders, .xcframework bundles and linguist-vendored/-generated files already count)
vendored = ["ios/ThirdParty/**"]
shortlist = 5 # how many of the most relevant tests the plan names

# a package's test command, by its folder (`.` for the root); {tests} = its selected test files, relative to that folder
[test.commands]
web = "pnpm --filter web exec vitest run {tests}"
"." = "uv run pytest -q {tests}"

# gm verify
[verify]
undecided_jobs = "run" # jobs whose condition only CI can work out (a script's outputs): run (default) or skip
# more commands with side effects (regular expressions), left out unless --allow-side-effects
side_effects = ['\binternal-sync\b']
services = false # true: run jobs with `services:` when each service's port is open here (off by default)

# gm wait --until ready: read from the base branch, not the working copy
[ready]
checks = "required" # the checks branch protection requires (all when it requires none), or all
approval = true # the approval branch protection requires
threads = "answered" # every review thread resolved, outdated or replied to; or resolved

# reviews that must arrive, when they come at all
[[ready.reviewers]]
login = "claude[bot]"
base = ["develop"] # it reviews pull requests into these (default: all)
paths = ["services/**"] # touching these (default: any change)
drafts = false # drafts too (default no)
within = "15m" # how long it takes at most (default 30m); later, it isn't waited for
every_push = false # it reviews each new commit, not once per pull request

# gm ci check: findings that are fine here
[[ci.allow]]
rule = "unchecked-files"
path = "examples" # a glob over the finding's file or folder; or `about:`
reason = "built by hand" # required

# gm explore and the explore tool
[explore]
apps = ["apps/*", "services/billing"] # folders that are apps of their own (default: package manifests' folders)
# test files that are machinery, not tests (conftest files and helpers are found on their own)
test_infrastructure = ["tests/support/**"]

# gm index --services, and deployables named in questions
# each such file declares one; `*` is its name
[[topology.deployables]]
declared = "infra/functions/*_config.py"
entry = "lambdas/{name}.py" # where its code is

[[topology.deployables]]
name = "billing-worker"
entry = "billing/worker.py"

# gm deps
[deps]
# folders whose lockfiles don't ship (default: poc, prototypes, examples, demos, sandbox, playground, …)
prototypes = ["labs/*", "POC"]

# gm design: where an app's own system is, when the defaults miss it
[design]
# its wrappers around the component library (default: components/ui or components/core)
primitives = ["web/src/kit"]
# theme modules or folders whose literal values are the tokens (default: the theme file and its theme/ folder)
theme = ["web/src/theme/palette.ts"]

# gm changelog release
[release]
files = ["crates/app/Cargo.toml", "web/package.json"] # set the new version in these
tag = "v{version}" # the release tag (the default)
```

### The base branch

What a change is measured against when no `--base` is given: `gm check`, `gm test --affected`, `gm verify`, `gm coverage`, `gm changelog`, `gm docs check` and the session-start context all use the same one, and print it with the reason they picked it.

1. On a long-lived branch (the default branch, or one in `keep_current` under `[branches]`): its copy on the remote, so a clean checkout has no changes.
2. Elsewhere: the long-lived branch this one was started from, the one with the fewest of its commits since they parted. On a tie, one that hasn't moved since, then the default branch.
3. The default branch is `default` under `[branches]`, else the remote's HEAD (`origin/HEAD`), else the first of main, master, develop and trunk that exists. When gm has to assume, it says so: `git remote set-head origin --auto` or the setting fixes it.

The remote's copy is used when it has everything the local branch has, so a local branch that has fallen behind is never the base.
