# CLI reference (`gm`)

`gm` is the single gittem binary. Build it with `cargo build --release` (it lands in `target/release/gm`) or install it with `cargo install --path crates/gm`. See [getting started](../guide/getting-started.md).

```
gm <COMMAND>
```

| Command | What it does |
|---|---|
| [`gm init`](#gm-init) | Start a new project: git, `.gittem/`, `AGENTS.md`, and add it to the hub |
| [`gm onboard`](#gm-onboard) | Bring an existing repository into gittem and report what it has |
| [`gm hub`](#gm-hub) | Run a hub: web GUI, API, code index, node coordinator |
| [`gm node`](#gm-node) | Connect this machine to a hub as a node |
| [`gm mcp`](#gm-mcp) | Stdio MCP server for coding agents |
| [`gm wait`](#gm-wait) | Block until something happens to a PR or branch |
| [`gm check`](#gm-check) | Verify the enforced rules in `.gittem/checks.yaml` |
| [`gm test`](#gm-test) | Run only the tests a change affects |
| [`gm deps`](#gm-deps) | Dependencies, licenses and vulnerabilities |
| [`gm sbom`](#gm-sbom) | Write a software bill of materials |
| [`gm design`](#gm-design) | Design system: tokens, components, DESIGN.md, live gallery |
| [`gm index`](#gm-index) | Index a repository locally and print a summary |

`gm --version` prints the version. `gm help <command>` or `gm <command> --help` prints a command's flags.

## Environment

| Variable | Used by | Meaning |
|---|---|---|
| `GITTEM_HUB` | `init`, `onboard`, `node`, `mcp`, `wait` | Hub URL (default `http://127.0.0.1:7420`) |
| `GITTEM_TOKEN` | the same, and `hub` | Hub token |
| `GITTEM_HOME` | all | gittem's data folder (default `~/.gittem`): token, projects, watches, caches |
| `GITTEM_OFFLINE=1` | `hub` | Don't look up packages on public registries |
| `GITHUB_TOKEN`, `GH_TOKEN` | `hub` | GitHub access; otherwise the `gh` CLI's sign-in is used |

`gm hub` and `gm init` / `gm onboard` also read the token from `~/.gittem/hub.token`. The hub creates that file if no token is given.

## Exit codes

Every command exits `0` on success and `1` on an error, except:

| Command | Codes |
|---|---|
| `gm check` | `0` OK (warnings allowed, or no checks file); `1` an `error` check failed; `2` the checks file is invalid |
| `gm wait` | `0` the event happened; `2` it was a failure (CI failed, changes requested, a conflict, a job failed); `124` `--timeout` passed; `1` the watch expired or was removed |
| `gm test` | the tests' own exit code; `0` when nothing is affected |
| `gm deps --check` | `1` on license errors, or with `--fail-on`, on vulnerabilities at or above that severity |

---

## `gm init`

Start a new project here (or in `PATH`): `git init -b main`, `.gittem/project.yaml`, `.gittem/checks.yaml` (empty, with an example), `AGENTS.md`, `CLAUDE.md` (which imports `AGENTS.md`) and `.gitignore`, then add it to the hub. Existing files are never overwritten. A folder that already has code is onboarded instead (see `gm onboard`); a folder that is already a gittem project just reports its status.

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

Bring an existing repository into gittem. It indexes the repository and reports git, the GitHub origin and sign-in, languages, test files and runners, CI/CD, agent rule files and gaps, checks (and how many prose rules could become checks), and the services map. It writes only `.gittem/project.yaml` (if missing) and adds the project to the hub. Existing files are never changed.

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

```sh
gm hub --repo ~/src/my-repo
gm hub --listen 0.0.0.0:7420 --repo ~/src/my-repo   # reachable from other machines
```

The hub prints the GUI URL with the token. Anyone with the token can run commands on your nodes.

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

## `gm mcp`

Stdio MCP server exposing the hub to coding agents (Claude Code, Codex, ...). Tools: [MCP reference](mcp.md).

```
gm mcp [OPTIONS] --token <TOKEN>
```

| Flag | Meaning |
|---|---|
| `--hub <HUB>` | Hub URL (env `GITTEM_HUB`, default `http://127.0.0.1:7420`) |
| `--token <TOKEN>` | Hub token (env `GITTEM_TOKEN`) |

```sh
claude mcp add gittem -- gm mcp --hub http://127.0.0.1:7420 --token <token>
```

## `gm wait`

Wait until something happens to a pull request or branch, then print it and exit. Run it as a background command and an agent is resumed when it exits. The wait is stored on the hub as a watch, so it survives hub restarts (`gm wait` retries until the hub is back).

```
gm wait [OPTIONS] --token <TOKEN>
```

| Flag | Meaning |
|---|---|
| `--hub <HUB>` | Hub URL (env `GITTEM_HUB`) |
| `--token <TOKEN>` | Hub token (env `GITTEM_TOKEN`) |
| `--pr <N>` | Pull request number |
| `--branch <BRANCH>` | Branch (default: the one checked out here, when no `--pr`) |
| `--until <EVENTS>` | Comma-separated: `merged`, `closed`, `ci`, `ci_failed`, `ci_passed`, `review`, `approved`, `changes_requested`, `conflict`, `base_moved`, `any`. `ci` means both CI events, `review` both review events. Default `merged,closed,ci,review,conflict`. |
| `--project <ID>` | Project id (default: the hub's default project) |
| `--timeout <SECONDS>` | Give up after this long (default: wait until it happens) |
| `--json` | Print the event as JSON |

Exit codes: `0` on the event, `2` when it was a failure (CI failed, changes requested, a conflict), `124` on `--timeout`.

```sh
gm wait --pr 123 --until merged,ci            # prints e.g. "CI failed on feat/retry", the detail and the run URL
gm wait --until ci --timeout 1800 --json      # this branch's CI, at most 30 minutes
```

## `gm check`

Verify the enforced rules in `.gittem/checks.yaml`. By default only files changed against the base are checked (committed since the merge-base, plus staged, unstaged and untracked files). File format: [checks.md](checks.md).

```
gm check [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--repo <PATH>` | Repository to check (default `.`) |
| `--base <REV>` | Base revision for the change (default: `base:` in the file, else main/master, else HEAD) |
| `--all` | Check the whole tree instead of only the change |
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

## `gm test`

Run the tests a change affects. The change against the base (working tree included) is traced through the code index to the tests that use it. Changes to dependencies or root test config (lockfiles, `pyproject.toml`, `package.json`, `Cargo.toml`, `go.mod`, root `conftest.py`, pytest/tox config) run the full suite. How selection works: [API reference](api.md#change-impact-apicodechanges).

```
gm test --affected [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--affected` | Select only the affected tests. Required: it is the only mode; run a full suite with its own command. |
| `--repo <PATH>` | Repository to test (default `.`) |
| `--base <REV>` | Base revision (default: main/master merge-base) |
| `--rev <REV>` | Select for this one commit (against its parent) instead of the working tree |
| `--cmd <CMD>` | Command to run, with `{tests}` replaced by the selected paths, e.g. `"uv run pytest -n 8 {tests}"`. Default: `pytest`, `cargo test -p`, `pnpm --filter`, `go test` as fits. |
| `--depth <N>` | How far to follow dependents (default 2) |
| `--plan` | Print the plan, don't run it |
| `--json` | With `--plan`, print the plan as JSON |

Exit code: the tests' own exit code; `0` when nothing is affected.

```sh
gm test --affected --plan
gm test --affected --cmd "uv run pytest -q {tests}"
```

To run the same selection on another machine, use the MCP tool `run_job` with `affected: true`, or `POST /api/jobs` with `affected`.

## `gm deps`

Every package the lockfiles pin, with licenses, the license check against the project license and `.gittem/licenses.yaml`, and (online) release dates, latest versions and known vulnerabilities. Only public-registry packages are looked up. See the [Dependencies guide](../guide/codebase.md#dependencies).

```
gm deps [OPTIONS]
```

| Flag | Meaning |
|---|---|
| `--repo <PATH>` | Repository (default `.`) |
| `--offline` | Don't look anything up online |
| `--check` | Exit 1 on license errors (and with `--fail-on`, on vulnerabilities): for CI |
| `--fail-on <SEVERITY>` | With `--check`: also fail on vulnerabilities of this severity or worse (`critical`, `high`, `moderate`, `low`) |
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

```sh
gm team invite
gm team join 'gittem-invite:http://100.101.102.103:7421#8c1f…'
gm team trust Maya
```

## `gm inbox`

Messages from teammates and their agents, for you or for the branch checked out here.

| Flag | Meaning |
|---|---|
| `--pending` | Print only unread messages, to stderr, and exit 2 when there are any (0 when none). Made for agent hooks |
| `--ack` | Mark them read |
| `--all` | Every team message, not just ones for you |

As a Claude Code Stop hook, it shows new messages to an agent before it stops:

```json
{ "hooks": { "Stop": [ { "hooks": [ { "type": "command", "command": "gm inbox --pending --ack" } ] } ] } }
```

## `gm cache`

The shared cache ([guide](../guide/team.md#shared-cache)).

```
gm cache run --inputs <paths> --outputs <paths> [--env <names>] -- <command>
gm cache stats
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

```sh
gm index --find create_job
gm index ~/src/monorepo --services
```
