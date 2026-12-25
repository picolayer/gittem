# Configuration files reference

gittem's settings are in two files, both called `gittem.toml`: one the repository shares, and one of your own on each machine. This page gives their full format, with types, defaults and the commands that use each section, and lists the other files gittem keeps. It helps people who set gittem up for a team, and agents that need the exact keys.

## At a glance

| File | Whose | What's in it |
|---|---|---|
| [`~/.config/gittem/gittem.toml`](#your-settings) | Yours, on this machine | The hub's memory, resources, compile caches |

The repository's file can be in either place, not both: with two of them gittem stops and says to keep one. `gm config` shows which files there are, the sections they have, and what in them isn't used: a section or key gm doesn't know, or a value that isn't allowed, each with its line and the name it's probably meant to be.

### From an older gittem

Settings used to be in many files: `.gittem/project.yaml`, `checks.yaml`, `worktrees.yaml`, `services.yaml`, `secrets.yaml`, `generate.yaml`, `quarantine.yaml`, `ci.yaml`, `verified-keys`, `licenses.yaml`, `docs.yaml` and `changelog.yaml`, and `resources.yaml` and `build-cache.yaml` in `~/.gittem`. They still work. A section in `gittem.toml` replaces the old file that had it.

```sh
gm config migrate --dry-run   # print the new file
gm config migrate             # write it, and delete the old ones
```

It keeps your comments, and checks that the new file says the same before it deletes anything. `--nested` writes `.gittem/gittem.toml`. A secrets policy you trusted with `gm secrets trust` has to be trusted again.

Three keys have a new name: `base` in `checks.yaml` is `checks_base` under `[branches]`, `docs` in `docs.yaml` is `files` under `[docs]`, and the lines of `verified-keys` are `trusted_keys` under `[ci]`.

### Other files in the repository

These are one file per entry, so that branches don't conflict over them.

| File | What it's for | Read by | Written by |
|---|---|---|---|
| [`.gittem/extensions/<id>/gittem-extension.yaml`](#gittem-extensionyaml) | An [extension](../guide/extensions.md): a tool of the team's own, plugged into gittem | `gm ext`, `gm mcp`, the hub | you |
| [`.gittem/changes/*.md`](#changes) | Changelog entries waiting for a release | `gm changelog`, `changelog`, the context engine | `gm changelog add`, `changelog`; `gm changelog release` removes them |
| [`.gittem/notes/*.md`](#notes) | Notes anchored to code | `gm notes`, `notes`, the context engine | `gm notes`, `notes` |

`gm init` also adds `.gittem/cache/` to a new `.gitignore`. Nothing in the current version writes there.

Other files gittem writes in a repository:

| File | Written by | When |
|---|---|---|
| `AGENTS.md`, and `CLAUDE.md` containing `@AGENTS.md` | `gm init` | In an empty folder, when the file is missing |
| `.mcp.json` | `gm up` | Adds `mcpServers.gittem` when it isn't there; other servers are kept |
| `DESIGN.md` | `gm design --write` | When you run it; `gm design --check` fails when it is out of date |
| `CHANGELOG.md` | `gm changelog release` | Folds the entries in `.gittem/changes/` into it |
| `.claude/settings.json`, `.codex/hooks.json`, `.gemini/settings.json` | `gm context install --project` | Adds gittem's context hooks |

### In gittem's data folder

The data folder is `$GITTEM_HOME`, or `~/.gittem` when it isn't set (see [environment variables](environment.md)). It belongs to one machine and is never committed.

| Path | Holds | Edit it? |
|---|---|---|
| `build-cache/` | The compile caches, their counts and the checkouts that use them | It's a cache |
| `hub.token` | The hub token (mode 600). `gm hub` and `gm up` create it when no token is given | Only to change the token |
| `hub.log` | Output of a hub that `gm up` started in the background, without its token | No |
| `hub-projects.json` | The projects the hub serves | No: `gm up` and `gm onboard` add projects |
| `hub-state.json` | Nodes and recent jobs | No |
| `hub-watches.json` | Watches | No |
| `hub-context-history.json` | Daily snapshots of agent-context quality | No |
| `hub-effects.json` | What agents started that keeps running (`gm effects`) | No |
| `hub-inbox.json` | What needs you, and what you marked read, done or snoozed (`gm inbox`) | No |
| `hub-feedback.json` | What was reported about gittem, and how often each kind of context was given (`gm feedback`) | No |
| `hub-identity.json` | The hub's signing key and the name it shows teammates | No |
| `team/` | Paired teammates' hubs, team settings, messages and what was read | No |
| `services-running.json` | Local services you had running, started again with the hub | No |
| `run/` | Process ids of programs a hub started, for clean-up after a crash | No |
| `worktrees/` | Per repository: the worktree template, spare copy, port slots, trash and setup state | No |
| `secrets/` | Per repository: the synced secrets (encrypted), their audit log, and the trusted policy | No: use `gm secrets` |
| `extensions/` | Per repository: which extensions you trust, the copies that run, their data folders, and the log of their calls | No: use `gm ext` |
| `agent-processes/` | Processes started for an agent, so `gm run` below them applies agent rules | No |
| `verified/` | Verified results (`gm verify --record`) | No |
| `base/` | Snapshots of base commits, for diagnostics and running tests on the base. The hub removes those unused for 14 days | No |
| `cache/` | Parse cache (`parse/`), dependency lookups (`deps/`), base diagnostics (`diag/`), the base's CI (`base-ci/`), flaky lists (`ci-flaky/`), and the shared build cache (`cas/`, `ac/`) | It's a cache: deleting it costs time, not settings. The hub [keeps it small](../guide/system.md#data-on-disk) |
| `ci-logs/` | Downloaded CI logs | It's a cache |
| `coverage/` | Coverage results per repository | No |
| `testruns/` | Test runs gittem saw, per repository, for flaky tests and `gm failures`. Those an older gittem kept without knowing which checkout they ran in only count for how long tests take | No |
| `node/<name>/` | A node's project snapshots | No |
| `state/hook-stash/` | Context held between two hook calls (Gemini CLI) | No |

## How gittem reads these files

- Paths and globs are relative to the repository root unless a section says otherwise.
- Most files are read from the working copy of the checkout. A few are read from the base or default branch, so a change can't loosen them for itself:

| What | Read from |
|---|---|
| `[ready]` | The base branch, its remote copy first |
| `[secrets]`, for agents | The default branch on `origin`, or a working copy a person trusted with `gm secrets trust` |
| `[worktrees]` and `[generate]`, for agents and for `setup_new` | The default branch on `origin` |
| `[[quarantine]]` | The default branch on `origin`; in CI, the base commit |
| `[ci]`: `verified_skips`, `full_suite`, `trusted_keys` | The pull request's base commit |
| An extension, for everyone | The checkout, when that content is what a person trusted last; else the default branch on `origin`, when a person trusted that one |

- A mistake in the file's TOML never counts as "no settings": secrets for agents are refused, CI runs every job, and `gm check` reports the line.
- A section or key gm doesn't know, and a value that isn't allowed, are never passed over in silence. `gm config`, `gm check`, `check_changes` and **Agent context → Checks** name each with its line and the nearest name gm knows, or the version of gm that is running, in case it's from a newer one. This goes for the old files too.
- What a command then does depends on the section. Some stop with an error, so a typo can't turn into a default. The others go on with the defaults, and a command run in a shell says so on stderr. Each section below says which.

## gittem.toml

The settings the team shares, committed in the repository. `gm onboard` writes the file when it is missing, `gm up` adds the `[tools]` section, and you edit the rest. Every section is optional.

Each section is read on its own by the commands that use it, and ignored by the others. When the file isn't valid TOML, a section that only tunes gittem falls back to its defaults, and the others stop with the error.

| Section | Read by | Unknown keys | When it doesn't parse |
|---|---|---|---|
| [`[tools]`](#tools) | `gm tools`, `gm up`, `gm diag`, `gm coverage`, `diagnostics`, `coverage`, the hub | named, not used | detected and default tools are used, and it says so |
| [`diagnostics`](#diagnostics-and-coverage) | the hub | — | read as a line, see below |
| [`coverage`](#diagnostics-and-coverage) | the hub | — | read as a line, see below |
| [`[branches]`](#branches) | `gm base`, every command that measures a change, the hub's background fetch, session-start context | named, not used | defaults, and it says so |
| [`[deps]`](#deps) | `gm deps`, the hub's dependency views | named, not used | defaults, and it says so |
| [`[design]`](#design) | `gm design`, `design_system` | named, not used | defaults, and it says so |
| [`[release]`](#release) | `gm changelog release` | error | the command stops with an error |
| [`[context]`](#context) | the context engine (agent hooks, `gm context`) | named, not used | defaults, and it says so |
| [`[feedback]`](#feedback) | `gm feedback issue`, the Feedback tab | named, not used | gittem's own tracker |
| [`[verify]`](#verify) | `gm verify`, `verify` | error | nothing is planned or run, and the answer says why |
| [`[ci]`](#ci) | `gm ci check`, `gm ci verified`, `ci` | error | no exception applies, CI skips nothing, and the answer says so |
| [`[ready]`](#ready) | `gm wait --until ready`, `ready` and `not_ready` events | error | defaults, and the readiness summary says why |
| [`[explore]`](#explore) | `gm explore`, `explore` | error | defaults, and it says so |
| [`[topology]`](#topology) | `gm index --services`, `services`, `explore` | error | defaults, and it says so |
| [`[build_cache]`](#build_cache) | what gittem runs: worktree steps, services, jobs, agents, `gm run` | named, not used | defaults, and it says so |
| [`[test]`](#test) | `gm test --affected`, `detect_changes` | named, not used | defaults, and it says so |
| [`[[checks]]`](#checks) | `gm check`, `check_changes`, `gm verify`, the hub | error | the error, with its line |
| [`[worktrees]`](#worktrees) | `gm worktree`, the hub | error | the command stops with an error |
| [`[generate]`](#generate) | `gm generate`, `gm check`, `gm worktree` | error | the command stops with an error |
| [`[services.<name>]`](#services) | `gm services`, `local_services`, the hub | error | the command stops with an error |
| [`[secrets]`](#secrets) | `gm secrets`, `gm run`, services and jobs with a stage | [see there](#secrets) | no secrets for agents |
| [`[[quarantine]]`](#quarantine) | `gm verify`, `gm ci quarantined`, `gm ci`, `ci_failure`, `ci_failed` events | error | nothing is quarantined, and the answer says so |
| [`[licenses]`](#licenses) | `gm deps`, the hub's dependency views | error | `gm deps` stops with an error |
| [`[docs]`](#docs) | `gm docs`, `architecture_docs`, the context engine | named, not used | defaults, and it says so |
| [`[changelog]`](#changelog) | `gm changelog diff`, `gm changelog check`, `changelog` | named, not used | defaults, and it says so |

`name`, `origin`, `default_branch` and `tests` at the top describe the project for people. No command reads them. To set the default branch, use [`default` under `[branches]`](#branches). For what agents may use of [secrets](#secrets) and [extensions](../guide/extensions.md), it counts as merged on `origin`, not as in the checkout.

A full example. Every value here is valid; most are the defaults, shown so you can see where each key goes:

```toml
# gittem.toml
name = "shop"
diagnostics = "off"
coverage = "track"

[tools.python]
typecheck = "mypy"
lint = "ruff"
format = "ruff-format"
test = "pytest"
coverage = "pytest-cov"

[tools.typescript]
lint = "off"

[branches]
default = "develop"
keep_current = ["develop", "release"]
fetch = true
every = 300
rebase_after_commits = 30
rebase_after_days = 3
instructions = ["AGENTS.md", "docs/agents"]

[context]
hints = "default"
messages = "team"
agent_rules = true
similar = true

[test]
python_files = ["test_*.py", "check_*.py"]
infrastructure = ["tests/support/**"]
vendored = ["web/vendor/**"]
shortlist = 5

[test.commands]
web = "pnpm --filter web exec vitest run {tests}"
"." = "uv run pytest -q {tests}"

[verify]
undecided_jobs = "run"
side_effects = ['\bdeploy-preview\b']
services = false

[ready]
checks = "required"
approval = true
threads = "answered"

[[ready.reviewers]]
login = "claude[bot]"
base = ["develop"]
paths = ["services/**"]
drafts = false
within = "15m"
every_push = false

[explore]
apps = ["apps/*", "services/billing"]
test_infrastructure = ["tests/support/**"]

[[topology.deployables]]
declared = "infra/functions/*_config.py"
entry = "lambdas/{name}.py"

[[topology.deployables]]
name = "billing-worker"
entry = "billing/worker.py"

[deps]
prototypes = ["labs/*"]

[design]
primitives = ["web/src/kit"]
theme = ["web/src/theme/palette.ts"]

[release]
files = ["pyproject.toml"]
tag = "v{version}"
```

### tools

The tool for each language and job: type checking, linting, formatting, tests and coverage. `gm up` records what it finds, so teammates and agents use the same tools.

```text
[tools.<language>]
<job> = "<tool name, or off>"
```

| Language | Covers | `typecheck` | `lint` | `format` | `test` | `coverage` |
|---|---|---|---|---|---|---|
| `python` | Python | `ty` (default), `pyright`, `mypy` | `ruff` (default) | `ruff-format` (default) | `pytest` (default) | `pytest-cov` (default) |
| `typescript` | TypeScript and JavaScript | `tsc` (default) | `oxlint` (default), `biome`, `eslint` | `oxfmt` (default), `biome-format`, `prettier` | `vitest` (default), `jest` | `vitest-cov` (default), `jest-cov` |
| `rust` | Rust | `cargo-check` (default) | `clippy` (default) | `rustfmt` (default) | `cargo-test` (default) | `cargo-llvm-cov` (default) |
| `csharp` | C# | `dotnet-build` (default) | none | `dotnet-format` (default) | `dotnet-test` (default) | `dotnet-cov` (default) |

- A job takes the configured tool, else a tool the repository's manifests mention, else the default. A default applies only when the repository has that language's project file.
- `off` turns a job off for that language.
- A name that isn't in the table, or belongs to another language or job, isn't used, and `gm config` names it.
- `gm up` adds the section only when there is none, so your edits are kept.
- `gm tools` shows the result, and for each tool whether it is `configured`, `detected` or a `default`.

### diagnostics and coverage

Two switches, at the top of the file, before the first section:

```toml
# gittem.toml
diagnostics = "off"
coverage = "track"
```

| Line | Default | Meaning |
|---|---|---|
| `diagnostics = "off"` | on | The hub doesn't type-check and lint worktrees after each edit. `diagnostics` and `check_changes` still check when asked. `GITTEM_DIAGNOSTICS=off` turns it off for the whole hub. |
| `coverage = "track"` | off | The hub runs the full test suite under coverage each time the default branch moves. |

Each is read as a line, so a mistake elsewhere in the file doesn't turn it back on. Spaces and a comment after the value don't matter: `diagnostics = "off"  # slow here` is off. A line that starts with `#` is a comment, not a setting.

### branches

What a change is measured against, and which long-lived branches the hub keeps current. See [The base branch](cli.md#the-base-branch) for how the base is chosen.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `default` | string | the remote's HEAD (`origin/HEAD`), else the first of `main`, `master`, `develop`, `trunk` that exists | The default branch: the one changes merge into |
| `keep_current` | list of branch names | `main`, `master`, `develop`, `dev`, `staging`, those the remote has | Long-lived branches besides the default branch. On one of these, the base is its remote copy |
| `fetch` | bool | `true` | Whether the hub fetches these branches in the background. `GITTEM_FETCH=off` turns it off everywhere |
| `every` | integer, seconds | `300` | Time between fetches. Values under 30 count as 30 |
| `checks_base` | branch or commit | the base branch | What `gm check` measures the change against, when it should always be the same one |
| `rebase_after_commits` | integer | `30` | Advise a rebase when the branch is this many commits behind |
| `rebase_after_days` | integer | `3` | …or when the oldest commit it is missing is this many days old |
| `instructions` | list of git pathspecs | `CLAUDE.md`, `AGENTS.md` and `GEMINI.md` in any folder, `.claude/rules`, `.claude/skills`, `.claude/agents`, `.claude/commands`, `.cursor/rules`, `.github/copilot-instructions.md`, `.github/instructions` | Agent instruction files. When the base changed one since the branch parted from it, the session is told which, and how to read the current version |

`gm base` prints the base and the reason it was chosen.

### deps

| Key | Type | Default | Meaning |
|---|---|---|---|
| `prototypes` | list of globs | folders named `poc`, `pocs`, `prototype(s)`, `example(s)`, `sample(s)`, `demo(s)`, `sandbox`, `playground(s)`, `experiment(s)`, `spike(s)`, or starting with `poc-` or `poc_` | Folders whose packages don't ship. A lockfile counts when the glob matches it or one of its folders. Setting this replaces the default names |

Used by [`gm deps`](cli.md#gm-deps).

### design

Where an app's own design system is, when the usual places miss it.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `primitives` | list of paths | `components/ui`, `components/core`, `ui` or `components/primitives` in the app (or its `src`) | Folders of the app's own wrappers around its component library |
| `theme` | list of paths | the app's theme file and the other modules in its folder | Theme modules or folders whose literal values are the tokens |

Used by [`gm design`](cli.md#gm-design) and `design_system`.

### release

| Key | Type | Default | Meaning |
|---|---|---|---|
| `files` | list of paths | none | Files whose version a release sets: `Cargo.toml`, `pyproject.toml`, `package.json`, or any JSON file with a top-level `"version"`. A Cargo package's entry in `Cargo.lock` follows |
| `tag` | string with `{version}` | `v{version}` | The release tag |

Unknown keys are errors. Used by [`gm changelog release`](cli.md#gm-changelog), which fails before it writes anything when a file can't take a version.

### context

How the context engine talks to agents in this repository.

| Key | Values | Default | Meaning |
|---|---|---|---|
| `hints` | `default`, `exact`, `off` | `default` | Hints about the code a prompt or a search names. `exact`: only names written as code on purpose and defined once. `false`, `no` and `none` also mean `off` |
| `messages` | `team`, `all`, `off` | `team` | Teammates' messages agents are told about. `team`: from hubs on other machines. `all`: also from a hub on this machine or a demo hub, labelled. `false`, `no` and `none` also mean `off` |
| `agent_rules` | bool | `true` | Before a file is read or edited, tell the agent this repository's rules for it: rule files scoped to its path, and the `CLAUDE.md` and `AGENTS.md` files of the folders holding it |
| `similar` | bool | `true` | Tell an agent who is on an issue already when it starts on one, and before it files an issue or opens a pull request, [the one that is there](../guide/in-flight.md#the-same-work-twice) |

### feedback

Where a [report about gittem](../guide/feedback.md#make-an-issue-of-one) goes when a person makes an issue of it.

| Key | Values | Default | Meaning |
|---|---|---|---|
| `tracker` | `owner/repo` | `picolayer/gittem` | The repository on github.com whose page for a new issue opens. Read from the project's main checkout; the person sees its name before the page opens. Anything else than `owner/repo` is an error |

### verify

| Key | Type | Default | Meaning |
|---|---|---|---|
| `undecided_jobs` | `run` or `skip` | `run` | CI jobs whose condition only CI can work out (a script's outputs, repository variables): run them here, or skip them |
| `side_effects` | list of regular expressions | none | More commands with side effects, on top of gittem's own. Steps that match are left out unless `gm verify --allow-side-effects` |
| `services` | bool | `false` | Run jobs that declare `services:` when each service's port is open on this machine. Off by default, because such jobs often write to the databases they find |

These settings say what must not run, so with a mistake in them, or in the file's TOML, `gm verify` plans and runs nothing and says which line to fix.

Used by [`gm verify`](cli.md#gm-verify) and the `verify` tool.

### build_cache

Whether this repository's builds go through a [compile cache](../guide/build-caches.md) that worktrees share.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `sccache` | bool | none | `true`: use sccache for Rust where it's installed. `false`: never here |
| `ccache` | bool | none | The same for ccache, with C and C++ built by CMake |

Without a value, each person decides (`gm cache on`). A person's `off` wins over `true`.

### ci

What the project says about its CI. `[[ci.allow]]` lists the findings of [`gm ci check`](cli.md#gm-ci-check) it accepts, with these keys:

| Key | Default | |
|---|---|---|
| `rule` | required | the rule, such as `unchecked-files` |
| `path` | any | a glob over the finding's file or folder |
| `about` | any | the job, pattern or expression, as `--json` has it |
| `reason` | required | why it's fine. An exception without one doesn't apply |

The other keys say which pull requests may skip CI jobs that a verified result covers. They are read from the pull request's base commit, so a change can't loosen them for itself. Unknown keys are errors, and a mistake skips nothing.

```toml
# gittem.toml
[ci]
verified_skips = ["main", "develop"]
full_suite = ["release/*"]
trusted_keys = ["4b8f0e2a9d7c6b5a43210fedcba987654b8f0e2a9d7c6b5a43210fedcba98765  ana@build-box"]
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `verified_skips` | list of globs | any branch | Pull requests into these branches may skip verified jobs |
| `full_suite` | list of globs | none | Pull requests into these branches never skip |
| `trusted_keys` | list | none | The public keys of the hubs whose verified results CI trusts: 64 hexadecimal characters, then a label. `gm verified --key` prints this hub's |

Pushes never skip. See [`gm ci verified`](cli.md#gm-ci-verified).

### ready

What "ready to merge" means for this repository. It is read as it is on the pull request's base branch, its remote copy first, so a branch can't loosen it for itself. See [Ready to merge](cli.md#ready-to-merge).

| Key | Values | Default | Meaning |
|---|---|---|---|
| `checks` | `required`, `all` | `required` | `required`: the checks branch protection requires, or every check when it requires none. `all`: every check |
| `approval` | bool | `true` | The approval branch protection requires must be given |
| `threads` | `answered`, `resolved` | `answered` | `answered`: a review thread counts once it is resolved, outdated, or someone other than its author replied last. `resolved`: only once it is resolved |
| `reviewers` | list | none | Reviews that must arrive, when they will come at all |

Each reviewer:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `login` | string | required | Its login. `claude[bot]`, `claude` and `Claude` are the same reviewer |
| `base` | list of branch names | all | It reviews pull requests into these |
| `paths` | list of globs | any change | It reviews only changes touching these |
| `drafts` | bool | `false` | It reviews drafts too |
| `within` | duration | `30m` | How long after the pull request is ready for review it reviews at most. After that it isn't waited for. Units `s`, `m`, `h`, `d`, combined as in `1h30m`; a bare number is minutes |
| `every_push` | bool | `false` | It reviews each new commit: its review must be of the last commit, and `within` counts from that commit |

Unknown keys, in `[ready]` or in a reviewer, make the whole section fall back to the defaults. `gm wait --until ready` says so in its summary.

### explore

| Key | Type | Default | Meaning |
|---|---|---|---|
| `apps` | list of globs | the folders of package manifests | Folders that are apps or packages of their own |
| `test_infrastructure` | list of globs | conftest files and the non-test files in test folders | Test files that are machinery (helpers, builders, fixtures), not tests |

With an unknown key the defaults count, and `gm explore` says so on stderr. Used by [`gm explore`](cli.md#gm-explore) and `explore`.

### topology

Deployables gittem can't find on its own, for the system map.

| Key | Type | Meaning |
|---|---|---|
| `deployables` | list | Each entry is one deployable by `name`, or a family of them by `declared` |

Each deployable:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string | none | Its name, as people say it (`billing-worker`) |
| `declared` | glob | none | Files that each declare one deployable. The part of the file name the `*` matches is its name |
| `entry` | string | required | The file that holds its code. `{name}` stands for the name |

An entry with neither `name` nor `declared` is skipped. With an unknown key the defaults count, and `gm index` says so on stderr. Used by [`gm index --services`](cli.md#gm-index), `services` and `explore`.

### test

How [`gm test --affected`](cli.md#gm-test) and `detect_changes` find and run tests.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `commands` | map of folder to command | gittem picks one per package | A package's test command, by its folder (`.` for the root). `{tests}` becomes that package's selected test files, relative to its folder. The command runs from the repository root |
| `python_files` | list of file-name patterns | pytest's own `python_files`, else `test_*.py`, `*_test.py` and `tests.py` | What pytest collects as tests |
| `infrastructure` | list of globs | none | Test code that is never a test itself (helpers, builders, fake servers). A change to it carries on to the tests that use it |
| `vendored` | list of globs | none | Code that isn't the project's own, besides build folders, `.xcframework` bundles and files `.gitattributes` marks `linguist-vendored` or `linguist-generated`. A change there needs no tests of its own |
| `shortlist` | integer | `5` | How many of the most relevant tests the plan names |

### checks

Enforced rules: patterns that must or mustn't appear, imports, files, line counts, commands, commit messages. Unknown keys are errors. The [checks reference](checks.md) has the full format and every kind.

```toml
# gittem.toml
[[checks]]
id = "no-print"
description = "No print() in billing code; use the logger"
kind = "forbid_pattern"
pattern = '\bprint\('
code_only = true
paths = "billing/**/*.py"
except = ["**/test_*.py"]

[[checks]]
id = "migrations-append-only"
description = "Never edit a migration that has been merged"
kind = "immutable"
paths = "migrations/"

[[checks]]
id = "conventional-commits"
kind = "commit_message"
severity = "warn"
```

| Top-level key | Type | Meaning |
|---|---|---|
| `version` | `1` | Optional; must be 1 |
| `base` | branch or commit | The base for "the change" in `gm check`. Unset: [the base branch](cli.md#the-base-branch) |
| `checks` | list | The rules. Kinds: `forbid_pattern`, `require_pattern`, `forbid_import`, `require_file`, `forbid_file` (also `forbid_path`), `max_lines`, `immutable`, `command`, `commit_message` |

Leave `base` unset unless the change should always be measured against one branch: the base branch gittem works out follows a default branch other than `main`, and a long-lived branch you work from.

Read by [`gm check`](cli.md#gm-check), `check_changes`, and the hub (`GET /api/checks`; in the GUI, **Agent context → Checks**).

### worktrees

How [`gm worktree`](cli.md#gm-worktree) and the hub set up a new worktree. Without the section, gittem detects install steps from tracked lockfiles. Unknown keys are errors, at the top level and in a step. The [worktrees guide](../guide/worktrees.md) explains templates and timing.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `steps` | list | none | Steps to add, or to replace a detected step of the same name |
| `detect` | bool | `true` | Detect install steps from lockfiles |
| `skip` | list | none | Detected steps to leave out, by name or folder |
| `copy` | list of globs | `**/.env`, `**/.env.local`, `**/.env.*.local`, `**/.envrc`, `**/.dev.vars`; none when the repository has a [secrets policy](#secrets) | Untracked files copied from the main checkout |
| `teardown` | list of commands | none | Commands run in a worktree before it is removed |
| `root` | path with `{repo}` | `{repo}.worktrees` | Where new worktrees go. `{repo}` is the repository folder's name. A relative path is relative to the main checkout's parent folder |
| `port_stride` | integer | `10` | Local services in the n-th worktree run on their port + n × this |
| `trash_days` | integer | `3` | Days a removed worktree can be restored |
| `snapshot_days` | integer | `3` | Days a [snapshot of uncommitted work](../guide/worktrees.md#going-back) is kept. `0`: none are taken |
| `snapshot_mb` | integer | `500` | Megabytes of files all the repository's snapshots may hold; past it the oldest go |
| `store` | `image` or `dir` | `image` for a checkout of 10,000 files or more | macOS: worktrees on a disk image, or plain folders. `GITTEM_WORKTREE_STORE` overrides it |
| `setup_new` | bool | `false` | The hub sets up worktrees other tools make (`git worktree add`, an editor, an agent app) a few seconds after they appear |

Each step:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `name` | string | required | Its name. Detected steps are named after their tool: `uv` at the root, `pnpm web` in `web/` |
| `run` | string | required | Shell command |
| `dir` | path | the worktree root | Folder it runs in |
| `inputs` | list of globs | none | Files whose content decides its result. A new worktree reruns the step only when they differ from the template's |
| `outputs` | list of folder names | none | Folders it produces (`node_modules`, `.venv`), searched under `dir`. Copied into worktrees other tools make |
| `stage` | string | none | Run with this secrets stage, through `gm run --stage` |
| `always` | bool | `false` | Run in every new worktree, even when the inputs match: for a step whose output records the worktree's own path |
| `warm` | string | none | A command run after `run` when the template is built, to fill build caches its copies inherit. Never run in a worktree |

Detected tools: `pnpm`, `bun`, `yarn`, `npm`, `uv`, `poetry`, `cargo`, `go`, `bundler`, `gradle`. Steps and teardown commands run with `CI=true` and the [worktree variables](environment.md#worktree-steps-and-teardown).

```toml
# gittem.toml
[worktrees]
skip = ["pnpm web/legacy"]
copy = ["**/.env", "certs/*.pem"]
teardown = ["docker compose down"]

[[worktrees.steps]]
name = "codegen"
run = "make generate"
inputs = ["api/openapi.yaml"]
outputs = ["gen"]

[[worktrees.steps]]
name = "migrate"
run = "./manage.py migrate"
dir = "services/api"
stage = "development"

# replaces the detected `uv` step
[[worktrees.steps]]
name = "uv"
run = "uv sync --frozen --all-extras"
inputs = ["uv.lock", "pyproject.toml"]
outputs = [".venv"]
```

Agents read this file from the default branch on `origin`, as does the hub for `setup_new`. People read the working copy.

### generate

The generators of the repository: commands that write files others read (API clients, protobuf code, database models). [`gm generate`](cli.md#gm-generate) runs the ones a change needs.

```toml
# gittem.toml
[generate]
detect = true # default: also use the ones recognized below
skip = ["buf"] # recognized ones to leave out, by name

# unique
[[generate.generators]]
name = "api-schema"
run = "python3 -m library.export_schema" # runs with sh, in `dir`
dir = "api" # default: the repository's root
inputs = ["library/**/*.py"] # files, folders or globs, relative to `dir`; `!` leaves some out
outputs = ["openapi.json"] # the same

[[generate.generators]]
name = "api-client"
run = "openapi-typescript ../api/openapi.json -o src/api.ts"
dir = "web"
inputs = ["../api/openapi.json"] # another one's output: this one runs after it
outputs = ["src/api.ts"]
stage = "dev" # optional: run with this secrets stage
```

- **Order** comes from the files: a generator that reads what another writes runs after it. A cycle is an error that names the files.
- **What counts as an input** besides `inputs`: the command itself, and any file it names (`python3 scripts/gen.py`). A generator's own outputs never count.
- **`node_modules/.bin` and `.venv/bin`** of `dir` and the folders above it come first on `PATH`.
- **Agents** use the section as it is on the default branch, as with [`[worktrees]`](#worktrees): a branch can't give itself a command to run. `gm generate` says when the checkout's differs.

- **New worktrees** come with the outputs git ignores: a declared generator that writes some is a [setup step](#worktrees) named `generate <name>`, after the installs. It runs in the template, and again only in a worktree whose branch has other inputs. `skip = ["generate api-client"]` under `[worktrees]` leaves one out. Committed outputs come with the checkout.

**Recognized without the section**, from their own configuration:

| Generator | Found by |
|---|---|
| buf | `buf.gen.yaml`, and each plugin's `out` |
| sqlc | `sqlc.yaml` or `sqlc.json`, versions 1 and 2 |
| GraphQL Code Generator | `codegen.yml`, `codegen.ts` and their kin, in a package that depends on `@graphql-codegen/cli` |
| OpenAPI Generator | the generators in `openapitools.json` |
| openapi-typescript | a script in `package.json` that runs it with `-o` |
| Prisma | a schema whose generator has an `output` in the repository |
| sqlacodegen | a line that runs it in a Makefile, justfile, Taskfile or `pyproject.toml`. It reads a running database, so it's listed and not run |

One that reads its schema from a URL, or whose outputs aren't written out in its configuration, is listed with the reason and not run: declare it here. Folders of tests, fixtures, examples and vendored code are left out. A declared generator takes the place of a recognized one with the same name or the same output.

### services

Local services the hub runs for a checkout. Unknown keys are errors, so a typo doesn't turn into a service without its secrets. The [local services guide](../guide/local-services.md) shows them in use.

```toml
# gittem.toml
[services.api]
description = "Orders API"
run = "uv run uvicorn shop.api:app --reload --port {port}"
stage = "development"
port = 8000

[services.web]
cwd = "web"
run = "pnpm dev --port {port}"
stage = "development"
port = 3000
depends_on = ["api"]
env = { API_URL = "http://localhost:{port:api}" }

[services.worker]
run = "uv run python -m shop.worker"
env = { LOG_LEVEL = "debug" }
restart = "always"
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `services` | map of name to service | none | The services |

Each service:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `run` | string | required | Shell command that stays in the foreground until stopped |
| `cwd` | path | the checkout root | Folder to run in |
| `stage` | string | none | Secrets stage. The command runs through `gm run --redact --stage <stage>` |
| `port` | integer | none | The service is ready once this port accepts connections. Also given as `$PORT` |
| `env` | map | none | Plain environment variables. Secrets belong in the secrets store |
| `depends_on` | list of names | none | Services to start first, and wait for when they have a port |
| `description` | string | none | Shown in place of the command |
| `restart` | `on-failure`, `always`, `no` | `on-failure` | When it ends on its own: start it again after a crash, after any exit, or never |

In a worktree, every port moves up by the worktree's offset. `{port}` (the service's own) and `{port:<name>}` (another service's) in `run` and `env` become the shifted numbers. The variables each service gets are listed in [environment variables](environment.md#local-services).

Read by [`gm services`](cli.md#gm-services), `local_services`, `GET /api/local-services` and the GUI.

### secrets

The secrets policy: where secrets come from, how their names map to variables, and what agents may use. It holds no values. An unknown key at the top level stops agents, who get no secrets until it is fixed, and gives people a warning with the nearest known key. Unknown keys under `agents`, and patterns that can't match, are errors for everyone. Unknown keys inside the other sections are named by `gm check` and not used. The [secrets guide](../guide/secrets.md) explains the rules for agents.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `source.kind` | string | `aws-secrets-manager` | Where secrets come from |
| `source.region` | string | none | AWS region |
| `source.profile` | string | none | AWS profile. `AWS_PROFILE` wins when set |
| `stages` | list | none | Stages (environments) the source holds |
| `default_stage` | string | the first stage, else `development` | The stage used when none is given |
| `naming.stage_prefix` | bool | `true` | `STAGE_NAME` belongs to that stage and is used as `NAME` |
| `naming.shared` | bool | `true` | Names without any stage's prefix go to every stage. With both `API_KEY` and `DEVELOPMENT_API_KEY`, development uses its own; `gm secrets sync` names the one it leaves out |
| `skip_tags` | map of tag to value | none | Secrets with any of these tags sync only in CI (`CI` is `true` or `1`, or `GITHUB_ACTIONS` is set), never to laptops |
| `personal` | list of `{match, as}` | none | Secrets that belong to one person; only the caller's own are fetched. `match` is a regular expression over the secret name, with `{STAGE}` for the stage in capitals and a group `user` for whose it is. `as` names the caller's own copy, with `{group}` filled from the match |
| `cross_stage` | map of stage to list of `{from, name, as}` | none | Another stage's secret under a name of its own. All three keys are required |
| `values` | map of stage to map of name to value | none | Plain values (placeholders, local URLs) that win over synced ones. Of the rules under `agents`, only `deny` applies to them |
| `apps` | list | none | Folders with a set of their own, used when a command runs inside them |
| `apps[].path` | path | required | The app's folder, from the root of the repository. gm warns when it isn't there |
| `apps[].strip_prefix` | string | none | Synced names with this prefix move to the app, without it |
| `apps[].take` | list | all with the prefix | Only these names move |
| `apps[].share` | list | none | Names the app also gets, kept in the root set |
| `apps[].values` | map of stage to map | none | Plain values for the app |
| `agents.stages` | list | the default stage only | Stages agents may run with |
| `agents.deny` | list of globs | none | Names never given to agents |
| `agents.commands` | list of globs | any | If set, the only commands agents may run with secrets |
| `secrets.agents.proxy` | list | none | Secrets agents' commands get a placeholder for; gm puts the value into HTTPS requests ([guide](../guide/secrets.md#protected-secrets-use-an-api-key-without-having-it)) |
| `agents.proxy[].name` | glob | required | The secret's name |
| `agents.proxy[].hosts` | list | required | Where the value may go: `api.example.com`, `*.example.com` (its subdomains), either with `:port` (443 without). No IP addresses |
| `agents.proxy[].url` | bool | `false` | Also replace the placeholder in the URL |
| `secrets.agents.approve` | list | none | Secrets agents get only after a person says yes ([guide](../guide/secrets.md#ask-a-person-first)) |
| `agents.approve[].name` | glob | required | The secret's name |
| `agents.approve[].every` | `session` or `run` | `session` | What one yes is good for |
| `secrets.agents.databases` | list | none | Postgres databases gm logs in to for agents' commands, which get a placeholder for the password ([guide](../guide/secrets.md#databases-without-the-password)) |
| `agents.databases[].url` | glob | | The variable with a `postgres://` URL |
| `agents.databases[].password`, `host`, `port`, `user` | strings | | Instead of `url`: the variables with each part, all four required |

```toml
# gittem.toml
[secrets]
stages = ["development", "test", "production"]
default_stage = "development"

[secrets.source]
kind = "aws-secrets-manager"
region = "us-east-1"
profile = "shop-dev"

[secrets.skip_tags]
PullScope = "ci-only"

[[secrets.personal]]
match = "^{STAGE}_DB_(?P<field>USERNAME|PASSWORD)_(?P<user>[a-z0-9_-]+)$"
as = "DB_{field}"

[secrets.values]
test = { PAYMENTS_TOKEN = "test-placeholder" }

[[secrets.apps]]
path = "web"
strip_prefix = "WEB_"
share = ["SENTRY_DSN"]

[secrets.agents]
stages = ["development", "test"]
deny = ["STRIPE_*", "*_ADMIN_*"]
```

Agents use the policy as merged on the default branch, or a working copy a person trusted with `gm secrets trust`. Read by [`gm secrets`](cli.md#gm-secrets), [`gm run`](cli.md#gm-run), and local services, worktree steps and jobs that name a stage. With a policy in place, new worktrees don't copy `.env` files, unless `[copy]` in [`gittem.toml`](#worktrees) names them.

### quarantine

Flaky tests that still run but don't block, each with an owner. Unknown keys are errors. 

```toml
# gittem.toml
[[quarantine]]
test = "tests/test_payments.py::test_retry_after_timeout"
owner = "@ana"
issue = "https://github.com/example/shop/issues/123"
since = "2026-12-18"
why = "failed, then passed on a re-run of the same commit 4 times since 2026-12-04"
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `test` | string | required | The test id as the runner prints it. A CI id that ends with it matches |
| `owner` | string | required | Who looks after it |
| `issue` | string | none | Link to the issue |
| `since` | string | none | Date it was quarantined |
| `why` | string | none | Why |

The list counts only as it is on the default branch (in CI: the base commit), so a change can't quarantine its own failing test. `gm ci quarantine --write` adds entries for tests on the CI flaky list, with owners from `CODEOWNERS` (in `.github/`, the root or `docs/`) or the file's history, and `?` when neither is known. See [`gm ci quarantine`](cli.md#gm-ci-quarantine).

### licenses

The license policy that [`gm deps`](cli.md#gm-deps) checks each package against. Unknown keys are errors: `gm deps` stops with the message, and the hub's views fall back to no policy.

```toml
# gittem.toml
[licenses]
project = "MIT"
distribution = "saas"
allow = ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC"]
deny = ["AGPL-3.0-only", "AGPL-3.0-or-later"]
ignore = ["left-pad"]
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `project` | SPDX id | from `LICENSE`, `Cargo.toml`, `pyproject.toml` or `package.json` | The project's own license, when no file says it |
| `distribution` | `distributed`, `saas`, `internal` | `distributed` | How the software reaches users: shipped, only run as a service, or never leaves the company |
| `allow` | list of SPDX ids | any | If set, only these licenses are allowed |
| `deny` | list of SPDX ids | none | Licenses never allowed |
| `ignore` | list of package names or purls | none | Packages exempt from the checks, after a review |

The [codebase guide](../guide/codebase.md#licenses) explains the checks.

### docs

Which Markdown files are architecture docs, for [`gm docs`](cli.md#gm-docs) and `architecture_docs`. A mistake gives the defaults, and `gm docs` says so on stderr.

```toml
# gittem.toml
[docs]
files = ["architecture/**/*.md", "services/*/README.md"]
records = ["architecture/history/**"]
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `files` | list of globs | `**/ARCHITECTURE.md`, `architecture/**/*.md`, `docs/architecture/**/*.md`, `**/adr/**/*.md`, `**/adrs/**/*.md`, `**/decisions/**/*.md`, `docs/design/**/*.md` | The architecture docs. Setting it replaces the defaults, so list every place you want checked. Only `.md` and `.mdx` files count |
| `records` | list of globs | none | Docs that record a plan or a past moment, not the system now. They aren't checked against today's code. Docs in folders named `proposals`, `rfcs`, `adr`, `decisions`, `incidents`, `postmortems`, `retros`, `archive` and similar are records already |

### changelog

Which folders are libraries and which are applications, where the manifests don't say, so `gm changelog diff` and `gm changelog check` know what counts as a public API. A mistake gives the defaults, and the command says so on stderr.

```toml
# gittem.toml
[changelog]
libraries = ["packages/sdk"]
applications = ["services", "tools"]
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `libraries` | list of paths or globs | worked out from the manifests | Folders whose public declarations are an API other code calls |
| `applications` | list of paths or globs | worked out from the manifests (a binary crate, a private package, a Go `main` package, …) | Folders where `pub` and `export` only organise the code. Their surface is their routes, schema and migrations |

A folder path also covers everything under it. See [`gm changelog`](cli.md#gm-changelog) and the [changelog guide](../guide/changelog.md).

## gittem-extension.yaml

The manifest of an [extension](../guide/extensions.md), in `.gittem/extensions/<id>/`. `gm ext validate` checks it. Unknown fields are errors.

| Key | Type | Default | |
|---|---|---|---|
| `id` | string | required | Lower-case words joined by `.` or `-`, at most 48 characters. The same as the folder's name |
| `version` | string | required | `x.y.z` |
| `description` | string | required | What it is for, in a sentence |
| `runtime.command` | list | required | The program and its arguments. Runs in the extension's folder and speaks MCP over stdio. No argument may leave the folder (`..`) |
| `runtime.build` | list of lists | none | Commands run once for a new version, before its first start |
| `runtime.timeout` | integer | 60 | Seconds one call may take, at most 600 |
| `permissions.network` | list | none | Hosts it talks to: `api.example.com`, `*.example.com`, `api.example.com:8443`. **Not enforced yet** |
| `permissions.repo` | `none`, `read`, `write` | `none` | What it does with the repository's files. **Not enforced yet** |
| `permissions.secrets` | list | none | Full names of the secrets it gets as environment variables |
| `permissions.stage` | string | the policy's default | The stage those secrets are from |
| `permissions.events` | list | none | Events it is told about |
| `surfaces.mcp_tools` | boolean | `true` | List its tools among an agent's tools. `false`: agents reach them through the `gittem` tool |
| `surfaces.hooks` | list of `{on, tool}` | none | The tool to call when an event happens. `on` has to be in `permissions.events` |
| `agent.approval` | map of tool to `required` | none | Tools an agent's call to waits for a person's yes |

Events: `worktree.created`, `worktree.removed`, `pr.opened`, `pr.merged`, `pr.closed`, `pr.reopened`, `pr.approved`, `pr.changes_requested`, `ci.passed`, `ci.failed`, `ci.finished`, `job.succeeded`, `job.failed`, `job.finished`.

A tool with `approval: required` can't be a hook's: nobody is there to ask when an event happens.

An extension is at most 2,000 files and 20 MB, without symbolic links. Files git ignores aren't part of it.

## changes/

One Markdown file per change, waiting for the next release: YAML front matter between `---` lines, then the text for the changelog.

```text
---
type: fixed
scope: billing
---
Payments that time out are retried once before the order fails.
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `type` | `added`, `changed`, `deprecated`, `removed`, `fixed`, `security` | required | The changelog section |
| `breaking` | bool | unset | `true`: it breaks callers (a major bump; minor before 1.0). `false`: a public signature changed but callers keep working. Unset: nobody said |
| `scope` | string | none | The package, app or area, in a monorepo |

The text after the front matter is required. Other front-matter keys are errors. Hidden files are ignored. A file that doesn't parse is reported with its name.

- `gm changelog add` and the `changelog` tool write an entry named after the branch (for example `fix-retry-payment.md`), with `-2`, `-3` added when the name is taken.
- `gm changelog check`, `pending` and the context engine read them.
- `gm changelog release` folds them into `CHANGELOG.md` and deletes them.

## notes/

Notes anchored to code: a decision, a rule or a gotcha that stays next to the code it is about, follows it when it moves, and asks for a look when it changes. One Markdown file per note.

```text
---
anchor: billing/payments.py#Gateway.charge
kind: decision
status: proposed
fingerprint: 34dd034742c501be
sketch: a5ef845a4e472a6756bd12920f3d362ba0ee839d2876c23d74abd28c56ed0fd2c5bf84bd3ae416979413c041af1ec358525776f7b7c68cee0ed9967c4d143be3
at: fda5058e78a53a7c4187afff80d2580fb542e029
author: claude-code
created: 2026-12-20
---
Two attempts, not three: the gateway treats a third retry within 5 s as a duplicate charge.
```

| Key | Type | Default | Meaning |
|---|---|---|---|
| `anchor` | string | required | What it is about: `.` (the repository), a folder (`billing/`), a file, or `path#Container.name`, optionally followed by block steps such as ` > for[0]` |
| `also` | list of anchors | none | Other files and symbols it is about. The note is shown there too, but changes there don't ask for a look, and a rename there isn't followed |
| `kind` | `decision`, `rule`, `gotcha`, `concept`, `question`, `lesson` | `gotcha` | What kind of note |
| `status` | `proposed`, `accepted` | `accepted` | `proposed`: written by an agent and not reviewed yet |
| `watch` | `body`, `surface`, `none` | a function's body; the public surface of a class, file or folder | What change asks for a look |
| `fingerprint`, `sketch`, `at` | strings | written by gittem | How the anchored code looked when the note was last checked, and at which commit |
| `author`, `created` | strings | written by gittem | Who wrote it and when |
| `from` | string | none | Where it was imported from; importing again skips it |

Write notes with [`gm notes add`](cli.md#gm-notes) or the `notes` tool rather than by hand: they fill in the fields gittem uses to follow the code. `gm notes check --fix` follows moved notes, `gm notes verify` records that a note still holds (and accepts a proposed one), and `gm notes import` brings in notes written for other tools.

## Your settings

One file per person and machine: `~/.config/gittem/gittem.toml`, or `$XDG_CONFIG_HOME/gittem/gittem.toml` when that is set. With `GITTEM_HOME` set to another folder, it is `$GITTEM_HOME/gittem.toml`, so that a second setup on the machine has its own. Nobody else gets these settings, and the repository's file can't set them.

```toml
# ~/.config/gittem/gittem.toml
[hub]
memory = "2 GB"

[resources]
idle_minutes = 15

[resources.docker]
manage = "auto"
idle_minutes = 30
engine = "orbstack"

[resources.postgres]
title = "Postgres"
start = "brew services start postgresql@17"
stop = "brew services stop postgresql@17"
ready = "pg_isready -q"
commands = ["psql", "pg_dump"]
start_timeout_s = 60

[build_cache]
sccache = true
size = "10G"
```

`gm resources memory`, `gm cache on` and Settings in the GUI change this file and leave the rest of it, comments included, as it is.

### hub and resources

How much memory the hub may use, the resources gittem may start for agents' commands, and when it stops them. Unknown keys are errors. The [resources guide](../guide/resources.md) explains leases.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `hub.memory` | `"auto"`, a size (`"800 MB"`, `"2 GB"`) or a part of the machine's memory (`"10%"`) | `"auto"` | How much memory the hub may use. `auto`: an eighth of the machine's memory, 512 MB at least and 1 GB at most. The least you can set is 256 MB. [What more or less changes](../guide/system.md#memory) |
| `resources.idle_minutes` | number | `15` | How long a session may go without using a resource before its lease ends |
| `resources.<name>` | table | the built-in ones found installed (`docker`, `podman`) | A change to a built-in resource, or a resource of your own |

Each resource:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `title` | string | the name | Shown in lists |
| `start`, `stop`, `ready` | commands | built in for `docker` and `podman` | Start it, stop it, and check that it is ready. A resource of your own needs all three |
| `list` | command | none | Prints one line per thing running in it, with its id and creation time, so gittem can tell agents' containers from yours |
| `commands` | list | built in | Commands that need the resource |
| `idle_minutes` | number | the top-level value | Idle time for this resource |
| `manage` | `auto`, `always`, `never` | `auto` | `auto`: start it when needed, stop it only if gittem started it. `always`: also stop it when you started it. `never`: don't start or stop it |
| `engine` | `orbstack`, `docker-desktop`, `colima`, `rancher-desktop` | none | For `docker`: the engine to start when the Docker CLI points at none that's installed |
| `start_timeout_s` | integer | `180` | Seconds to wait for it to be ready |

Read by [`gm resources`](cli.md#gm-resources), the `resources` tool and the hub.

### your build cache

Which compile caches are on for you. Unknown keys are errors, and a mistake turns the caches off. The [guide](../guide/build-caches.md) says what they do.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `build_cache.sccache` | bool | none | `true`: on in every repository that doesn't refuse it. `false`: off, whatever a repository says. Unset: the repository's [`[build_cache]`](#build_cache) decides |
| `build_cache.ccache` | bool | none | The same for ccache |
| `build_cache.size` | whole number with K, M, G or T | `"5G"` | The most each cache may take on disk |
| `build_cache.dir` | folder | `build-cache` in the data folder | Where the caches are kept |
