# Checks and verify

Before a change is called done, gittem checks it the way the team and CI would: the rules the team wrote down, the type and lint errors the change added, and the CI jobs a pull request with it would start, run on this machine before the push. Agents and people get the same answers from the CLI, the MCP tools and the GUI, so "done" means the same thing for both.

| | |
|---|---|
| GUI | **Agents → Agent context → Checks** (`/context?tab=checks`) and **Toolchain**; on **Work → Worktrees**, an open row's new type and lint errors and its verified result |
| CLI | [`gm check`](../reference/cli.md#gm-check), [`gm diag`](../reference/cli.md#gm-diag), [`gm tools`](../reference/cli.md#gm-tools), [`gm verify`](../reference/cli.md#gm-verify), [`gm verified`](../reference/cli.md#gm-verified), [`gm ci verified`](../reference/cli.md#gm-ci-verified) |
| MCP | [`check_changes`](../reference/mcp.md#check_changes), [`diagnostics`](../reference/mcp.md#diagnostics), [`verify`](../reference/mcp.md#verify), `project_tools` and `verified` ([tools made of commands](../reference/mcp.md#tools-made-of-commands)) |
| API | [`GET /api/checks`](../reference/api.md#enforced-rules), [`GET /api/diagnostics`, `GET /api/tools`](../reference/api.md#toolchain-diagnostics-and-coverage), [`POST /api/verify`, `GET /api/verified`](../reference/api.md#verified-results-apiverify-apiverified) |

## Which check answers what

| Question | CLI | MCP | What runs |
|---|---|---|---|
| Does the change follow the team's rules? | `gm check` | `check_changes` | file and git reads; never a command |
| Did it add type or lint errors? | `gm diag` | `diagnostics` | the project's type checkers and linters, on the change and on its base |
| Would CI pass? | `gm verify` | `verify` | the CI jobs a pull request would start, with test steps narrowed to the tests the change reaches |
| Did someone verify this commit? | `gm verified` | `verified` | nothing: it reads a signed record |
| Which tools does the project use? | `gm tools` | `project_tools` | nothing: it reads config files |

A day's use, in a worktree with a change:

```sh
gm check                  # the team's rules, on the change
gm diag                   # type and lint errors the change added
gm verify --plan          # what CI would run for this change, without running it
gm verify                 # run it here, before the push
```

An agent calls `check_changes` before it says it's done and fixes every `error`, reads `diagnostics` after editing, and calls `verify` before it pushes. Its hooks also tell it about failing rules and new type errors when it stops ([context hooks](agents.md#context-without-asking)).

## Enforced rules: `gittem.toml`

A rule in `CLAUDE.md` or `AGENTS.md` is a sentence an agent can skip. A rule in `gittem.toml` is checked on every change, whoever made it. Each check has an `id`, a `description` (the rule in words), a `kind`, the `paths` it applies to, and a `severity`: `error` fails the check, `warn` only reports.

```toml
# gittem.toml
[[checks]]
id = "no-console-log"
description = "No console.log or console.debug in the web GUI (tests and tooling excepted)"
kind = "forbid_pattern"
pattern = 'console\.(log|debug)\('
paths = "web/src/**/*.{ts,tsx}"
except = ["**/*.test.{ts,tsx}", "**/*.spec.{ts,tsx}"]

[[checks]]
id = "conventional-commits"
description = "Commit messages follow Conventional Commits 1.0.0"
kind = "commit_message"
```

| Kind | Use it for |
|---|---|
| `forbid_pattern`, `require_pattern` | code that must not appear (`console.log` in `src/`), or must (a license header in the first lines) |
| `forbid_import` | import boundaries: components never import pages, `crates/` never imports `web/` |
| `require_file`, `forbid_file` | every package has a `README`; no `package-lock.json` in a pnpm repository, no committed `.env` |
| `code` | the shape of code, as an [ast-grep rule](../reference/checks.md#rules-about-the-shape-of-code): every `requests` call sets a timeout, a function that writes to `orders` also calls `audit()`. The rules of an `sgconfig.yml` run too |
| `max_lines` | keep files under a size |
| `immutable` | files that exist on the base must not change, so `migrations/**` stays append-only |
| `commit_message` | [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) for every commit of the change |
| `command` | a command of your own, such as `cargo clippy -- -D warnings`. Only `gm verify` runs these |

Every field, glob and kind is in the [checks reference](../reference/checks.md). To allow one line on purpose, put `gittem-allow: <check id>` in a comment on that line or the line above.

### `gm check`

`gm check` checks the files the change touches: those committed since the merge-base with the base branch, plus staged, unstaged and untracked ones. `--all` checks the whole tree. The base is `--base`, else `base:` in the file, else [the base branch](../reference/cli.md#the-base-branch). A worktree of gittem whose change added a `console.log` and was committed as `wip scroll steps`:

```text
$ gm check
gm check · 11 checks · change vs origin/main @ 4445cafb03 (`main` is the default branch: its copy on the remote) · 2 changed files · 66.3 ms
  FAIL  no-console-log           No console.log or console.debug in the web GUI (tests and tooling excepted)  (1 violation)
        web/src/lib/format.ts:18  `console.log(` is not allowed here  | console.log("duration", ms)
  ok    ui-kit-stays-generic     Components never import from pages (pages compose components, not the other way round)
  …
  plan  clippy                   cargo clippy passes with no warnings
                                 `gm verify` runs command checks, with CI's steps; `gm check` doesn't run commands
  FAIL  conventional-commits     Commit messages follow Conventional Commits 1.0.0, `type(scope): description`; see CONTRIBUTING.md  (1 violation)
                                 1 commit since 4445cafb03
        commit c99a574c78  the first line needs a type, an optional scope and a colon, e.g. `fix(hub): keep the token out of logs`  | wip scroll steps
failed: 8 passed, 2 failed (2 error, 0 warn), 1 skipped
```

It exits `0` when every `error` check passes (warnings allowed, or there is no checks file), `1` when one fails, and `2` when the checks file is invalid. `--json` prints the report in the shape of `GET /api/checks`.

**Switching a rule on in an old repository.** Existing code often breaks a new rule. `gm check --record no-print` writes what breaks it today to `.gittem/known/no-print.txt`, a count per file. The rule can then be an `error` at once: a new violation fails, the old ones don't, and the counts can only go down. See [known violations](../reference/checks.md#known-violations).

### Commit messages

`--message-file` checks one message against the `commit_message` checks, before the commit exists. `-` reads it from standard input:

```text
$ printf 'Fixed the scroll test\n' | gm check --message-file -
gm check: the commit message `Fixed the scroll test` doesn't follow the project's rules:
  FAIL  conventional-commits: the first line needs a type, an optional scope and a colon, e.g. `fix(hub): keep the token out of logs`
  Format: type(scope): description, e.g. `feat(cli): add gm base`. See https://www.conventionalcommits.org/en/v1.0.0/
```

Agents do the same with `check_changes {"message": "…"}` before `git commit`.

### In git hooks and in CI

```sh
#!/bin/sh
# .git/hooks/pre-commit (chmod +x): block commits that break an error check
exec gm check --base HEAD
```

```sh
#!/bin/sh
# .git/hooks/commit-msg (chmod +x): block messages that break a commit_message check
exec gm check --message-file "$1"
```

For a pre-push hook, use `gm check --base origin/main`.

In CI, check everything the pull request changes. The checkout needs the history down to the merge-base, so fetch it whole. A squash merge makes the pull request's title the commit message, so check the title too:

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- run: |
    curl -fsSL https://raw.githubusercontent.com/picolayer/gittem/main/scripts/install.sh | sh
    echo "$HOME/.local/bin" >> "$GITHUB_PATH"
- run: gm check --base "origin/${{ github.base_ref }}"
- env: { TITLE: "${{ github.event.pull_request.title }}" }
  run: printf '%s\n' "$TITLE" | gm check --message-file -
```

The **Checks** tab has the same three snippets, ready to copy.

### `check_changes`, the agent's call

`check_changes` runs the same checks on the change and answers in a shape made for an agent: what failed, where, and what to do next. For the change above:

```json
{"ok":false,"mode":"change","base":"main","base_sha":"4445cafb03…","changed_files":2,"config_errors":[],
 "summary":{"checks":11,"passed":8,"failed":2,"errors":2,"warnings":0,"skipped":1,"violations":2},
 "failing":[{"id":"no-console-log","rule":"No console.log or console.debug in the web GUI (tests and tooling excepted)","severity":"error","violations":1,
             "where":[{"at":"web/src/lib/format.ts:18","message":"`console.log(` is not allowed here","excerpt":"console.log(\"duration\", ms)"}]},
            {"id":"conventional-commits",…,"where":[{"at":"commit c99a574c78","message":"the first line needs a type, …","excerpt":"wip scroll steps"}]}],
 "skipped":[{"id":"clippy","status":"planned","note":"`gm verify` runs command checks, with CI's steps; `gm check` doesn't run commands"}],
 "type_and_lint_errors":0,
 "hint":"Fix the `error` violations above (or, for a deliberate exception, add `gittem-allow: <check id>` on or above the line) and run check_changes again."}
```

`ok` is false when an `error` check fails, or when the change added type or lint errors (`type_and_lint_errors`, counted as [`diagnostics`](#type-and-lint-errors-gm-diag-and-diagnostics) reports them). `all: true` checks the whole tree, `base` sets the base, and `message` checks a commit message instead.

### When there is no checks file

No checks file means nothing was checked, and gittem doesn't call that a pass: `check_changes` answers `"ok": null` and `"checked": 0`. It lists up to five checks the repository already runs some other way under `repository_checks`, those CI runs first, each with its command. gittem finds pre-commit hooks; ruff and the type checker in use (ty, mypy or pyright) from `pyproject.toml` (through `uv run` when there is a `uv.lock`); a `package.json`'s `lint` and `typecheck` scripts; clippy; golangci-lint; `make lint`; and scripts named `check_*`, `lint_*` or `verify_*` at the top level or in `scripts/`, `tools/`, `bin/` or `ci/`. When a project has signs of two type checkers, such as a `[tool.mypy]` section left behind after a move to ty, it's the one CI or pre-commit runs, then the one it depends on; `gm diag` picks the same one. `gm check` prints the whole list, with a `kind = "command"` check for each:

```text
$ gm check
gm check: no checks in ~/src/gittem: nothing was checked, so this is not a pass
This repository's own checks, to run yourself:
  clippy                       cargo clippy --all-targets -- -D warnings   (Cargo.toml)

As checks `gm verify` runs, to paste into gittem.toml:

checks:
  - id: clippy
    description: 'clippy (Cargo.toml)'
    kind: command
    run: 'cargo clippy --all-targets -- -D warnings'
```

The **Checks** tab shows them under **This repository's own checks**, with **Copy for gittem.toml**. It also drafts a check for each prose rule in the agents' instruction files that a machine can verify ("use pnpm, not npm", "never edit migrations", "keep files under 400 lines"), under **Prose rules that could be enforced**. A prose rule counts as enforced once a check's `source` names its file and line, or its `description` says the same thing ([suggestions](../reference/checks.md#suggestions-from-prose-rules)).

## Type and lint errors: `gm diag` and `diagnostics`

`gm diag` runs the project's own type checkers and linters on the change and on its base commit, and shows only the problems the change introduced. A problem is matched by tool, rule, file, message and the line's text, not by line number, so code that only moved isn't new. It exits `1` when the change added an error. `--jobs typecheck,lint` picks the jobs, and `--base none` shows every problem. The base's result is cached per commit, and teammates' hubs share it.

The hub does the same for every worktree it watches, with the type checkers kept running, and rechecks 400 ms after an edit. An agent reads the result with `diagnostics` instead of running the checker:

```text
// diagnostics {}
1 new error from your change (ty, ruff; 0 already on the base branch, not shown).

calc.py:7:16 ty invalid-explicit-return Return type does not match returned value: expected `int`, found `Literal["nope"]`
    return "nope"
```

Checks after an edit stay out of your way:
- They run at a low priority for processor and disk, and each tool uses a quarter of the cores, 4 at most. If you set a tool's own variable for the hub (`TY_MAX_PARALLELISM`, `RAYON_NUM_THREADS`, `GOMAXPROCS`, `CARGO_BUILD_JOBS`), that counts instead.
- The next edit stops a check that is still running, and files that are as they were at the last check aren't checked again.
- Compilers write to a folder of their own (`target/gittem-check`, `obj/gittem-check`), so your build never waits for a check or finds its files replaced. .NET builds use no shared compiler server, which would go on running outside gittem.

A check you or an agent asks for runs at full speed.

`all: true` also lists warnings. `GITTEM_DIAGNOSTICS=off` for the hub, or `diagnostics = "off"` in `gittem.toml`, stops the automatic checks; `gm diag` and `diagnostics` still check on request.

## The project's toolchain: `gm tools`

`gm diag`, `gm coverage` and the hub's checks after an edit run the project's own tools. `gm tools` shows which, per language and job. Each comes from `[tools]` in [`gittem.toml`](../reference/cli.md#project-settings) if set, else from what the repository already uses, else from gittem's defaults for a language the repository is built in. A missing tool comes with its install command. In gittem:

```text
$ gm tools
rust        typecheck  cargo-check   detected   .                        ok
rust        lint       clippy        detected   .                        ok
…
typescript  typecheck  tsc           detected   web                      missing: pnpm add -D typescript
typescript  lint       oxlint        detected   web                      missing: cd web && pnpm install
typescript  test       vitest        default    desktop, web             missing: pnpm add -D vitest
```

The **Toolchain** tab and the `project_tools` tool show the same list.

## `gm verify`: what CI would run, run here

`gm verify` reads the repository's GitHub Actions workflows and keeps the jobs a pull request with this change would start: workflows that run on pull requests or on pushes to any branch, whose path filters the change matches. Lint and type checks run as CI writes them. Test steps are narrowed to the tests the change reaches, as [`gm test`](tests.md) selects them. Then come the repository's own checks: the `kind = "command"` checks in `gittem.toml` whose `paths` the change touches, and its pre-commit hooks on the changed files when no workflow runs them. Everything left out is listed with its reason. A test step whose runner finds no test in the files it was given isn't verified: it's marked `?`, its files are named and the exit code is 1, unless another step has the same files. `--plan` shows the plan without running anything:

```text
$ gm verify --plan
gm verify: 2 changed files against origin/main (4445cafb0), the default branch of `origin`. CI would start 3 jobs in ci.yml. The repository's own checks: clippy. Tests the change reaches: 3 of 4 test files.

ci.yml · Web GUI
  check  (web) pnpm lint
  check  (web) pnpm format:check
  build  (web) pnpm build

ci.yml · gittem checks
  build  cargo build --locked --bin gm
  run    ./target/debug/gm check --base "$BASE"
  run    ./target/debug/gm changelog check --base "$BASE"

gittem.toml · clippy
  check  cargo clippy --all-targets -- -D warnings

Left out:
  sets up the runner (11): actions/checkout@3d3c42e5…; actions/setup-node@8fccf151…; pnpm install --frozen-lockfile; Rust (rust-toolchain.toml), and 3 more
  its condition is false here (2): Format; Clippy
  needs CI to fill in ${{ github.event.before }} (1): Base
  no Rust crate is affected (1): Test
  …
  workflow pages.yml: runs on pushes to main
  workflow release.yml: runs on tags
```

| Kind of step | What `gm verify` does |
|---|---|
| `check` | runs as written; `pre-commit/action` on the changed files only |
| `test` | narrowed to the affected tests for pytest, `go test`, `cargo test` and nextest, vitest and jest, tox and nox; skipped when it reaches none; whole when the change can affect every test |
| `build`, `run` | runs as written |
| `setup` | left out: the worktree is assumed ready. `--setup` runs the installs too |
| `ci` | left out: uploads, containers, CI's own variables |

Steps that reach outside the checkout (cloud CLIs, deploys and publishes, secret pulls, stopping processes, `git push`) are left out unless you pass `--allow-side-effects`. Steps that need GNU tools a Mac lacks are reported as an environment mismatch, not a failure. A matrix runs one version of each toolchain on this machine's OS. A failed step shows its failing tests and the lines that say why. `--only check,test` runs some kinds, `--job NAME` some jobs, `--all` runs test steps whole, `--fail-fast` stops at the first failure, `--logs DIR` keeps each step's output. It exits `1` when a step fails. Every rule is in [`gm verify`](../reference/cli.md#gm-verify).

The `verify` tool runs the same for an agent. With uncommitted changes it runs where the agent is and keeps no record. On a committed tree the hub runs it and keeps a signed result.

### Verified results: `--record` and `gm verified`

`gm verify --record` asks the hub to run the verification on the worktree's committed tree and keep the result, signed with the hub's key. The worktree must have no uncommitted changes, so the result belongs to one commit and tree. It builds on the newest passing result of `HEAD` or the 30 commits before it: a test step that passed there runs only the tests the diff since reaches, and one whose tests didn't change is carried over. The record holds every step that ran with its result and log, what was left out and why, the toolchain versions and the machine. An agent can start a verification, but nothing lets it write or edit a result.

`gm verified` shows the result for a commit (default `HEAD`), and whether its signature checks out:

```text
$ gm verified
5e1f0c3a9b27 verified: 6 steps passed in 2m36s on build-box (macos, aarch64).
Tree 5d0e2b7f91a4, compared with 4445cafb03f4 (3 changed files; tests: 3 of 4 test files). Started 2026-12-20T14:02:11Z.
Signed by hub 7c1e9a40 (this hub): the signature checks out.

ci.yml · Web GUI
  ok   check    14.2 s  pnpm lint
  ok   check     3.1 s  pnpm format:check
  ok   build    41.8 s  pnpm build
…
```

It exits `0` for a valid passing result, `1` for a failed or invalid one, and `2` when the commit has none. It says whose key signed it: this hub, a teammate's hub (by its pinned key, see [`gm team`](../reference/cli.md#gm-team)), or a key this hub doesn't know. A record edited after it was signed, or whose tree doesn't match the commit, is reported as not matching. The worktree row on **Worktrees** shows it under **Verified here**.

### Skip a CI job a trusted hub verified: `gm ci verified`

A pull request whose commit a trusted hub verified doesn't need CI to run the same steps again. To let CI skip them:

1. Trust the hub: `gm verified --key` prints the hub's public key as a line (`<key>  user@host`). Add it to `trusted_keys` under `[ci]` in `gittem.toml`. Review and merge it like any change.
2. Say where skips are allowed, in `gittem.toml` on the base branch: `verified_skips = ["main"]` lets pull requests into `main` skip, and `full_suite = ["release/*"]` never skips for those.
3. Publish the result with the push: `gm verify --record --publish` posts the commit status `gittem/verified` and pushes the signed record as `refs/gittem/verified/<commit>`.
4. In each job, with `gm` on the runner's `PATH`, ask before the steps:

```yaml
- uses: actions/checkout@v4
- id: gittem
  run: gm ci verified --job ${{ github.job }} --matrix '${{ toJSON(matrix) }}'
- run: pytest
  if: steps.gittem.outputs.verified != 'true'
```

`gm ci verified` needs no hub: it reads git and the GitHub Actions event, and fetches the base commit and the record itself. It sets the step outputs `verified` and `reason`, writes the reason to the job summary, and never fails the job:

```text
verified, skipping: verified on ana@build-box at 2026-12-20T14:02:11Z: 3 steps passed (3 of 4 test files)
not verified, running: CI runs a different tree than the one verified: the base moved since 5e1f0c3a9b27 was verified. Rebase or merge, verify again and push
```

A job is skipped only when the record is for the pull request's head and its signature checks out, the signing key is in `trusted_keys` in `gittem.toml` on the base commit (never on the change itself), CI checked out exactly the verified tree, `[ci]` in `gittem.toml` on the base allows it, and the record holds this job with these matrix values and every step passed. Pushes never skip, so the full suite still runs on the default branch. `GITTEM_VERIFIED=off` turns it off. [`gm ci escapes`](ci.md#what-the-prs-checks-missed-gm-ci-escapes) shows what that full suite caught and the pull requests' checks didn't.

## In the GUI

**Agents → Agent context → Checks**:

- **Whole tree** or **This change vs main**, and **Run checks** to run them again.
- One row per check: its status (pass, fail, warning, skipped, planned for `command` checks, or disabled), its kind, paths and source. A failing row opens to every violation with its file, line and excerpt.
- Problems in `gittem.toml` itself, with their line.
- Without a checks file: **This repository's own checks** and **Prose rules that could be enforced**, as YAML to copy.
- The pre-commit hook, the commit-message hook and the CI lines.

**Toolchain**, on the same page, lists each tool with its job and language, how it was chosen (configured, detected or default), and the program's path or, when it's missing, the command that installs it. On **Work → Worktrees**, an open row shows the type and lint errors its change introduced, with **check now**, and its verified result.

## Limits

- `gm check` and `check_changes` never run commands. `kind = "command"` checks run only in `gm verify`.
- `forbid_import` reads imports line by line for Rust, TypeScript and JavaScript, Python and Go. Imports in other languages aren't checked.
- `check_changes` checks the agent's own checkout, a linked worktree included, or the one its `path` is in. `checkout` in the answer says which. The **Checks** tab, and `GET /api/checks` without `cwd`, check the checkout the hub serves (the folder added to the hub).
- `gm verify` reads GitHub Actions workflows only. Without them, it runs the repository's own checks. A job that runs on Windows, uses `services:` (unless `services = true` under `[verify]` and each port is open here), or has a matrix CI computes doesn't run here, and the plan says so.
- `--publish` posts the commit status on github.com only.
- The signature shows which hub made a result and that nobody edited it since. It doesn't stop a process running as the same OS user from reading the hub's key.

Worked examples: [from an issue to a merged pull request](../walkthroughs/fix-a-bug.md), and [keep agent instructions true](../walkthroughs/agent-instructions.md).

## Generated code

An API client, protobuf code or database models are written by a generator, from a schema someone changes. Forget to run it and CI fails; edit the output by hand and the next run undoes it.

- **`gm generate`** runs the generators your change needs and no others, each after the ones whose output it reads, and says which files they wrote. It recognizes buf, sqlc, GraphQL Code Generator, OpenAPI clients and Prisma from their configuration; declare the rest in [`gittem.toml`](../reference/config.md#generate) with a command, inputs and outputs.
- **`gm generate --check`** changes nothing and names what's out of date, with the generator. Use it in CI. [`gm verify`](../reference/cli.md#gm-verify) runs it before the push when the change reaches a generator.
- **`gm check`** names a [generated file edited by hand](../reference/checks.md#generated-files), its generator and what to change instead.

**New worktrees** start with the generated files git ignores: declared generators that write some run in the worktree template, and again only where the branch's inputs differ.

**Conflicts in generated files.** Two branches that change the same schema conflict in everything written from it, and resolving that by hand is pointless: the right content is whatever the generator writes from the merged schema. `gm generate --merges on`, once per clone, has git keep one side and gittem run the generator when the merge or rebase is done. The result is staged for you to commit. The Conflicts page then lists those files apart. `gm generate --merges off` [takes it all out](../reference/cli.md#gm-generate).

Agents have the MCP tool `generate`. One that tries to edit a file marked "do not edit" is told which generator writes it. In the GUI, **Agent context → Checks** lists the generators in order, with what each reads and writes and whether it has to run.

## Credentials in a change

A token pasted into a file to try something out is easy to commit and costly once it's pushed. gittem reads the lines a change adds for tokens, keys and passwords, and the agent that added one hears so right after the edit, before there is a commit:

```text
$ gm check
  FAIL  credentials  A change adds no credentials  (1 violation)
        shop/mail.py:12  a SendGrid key, starting `SG.x`
```

Nothing needs to be set up. The value itself is never shown. `gm verify` and the MCP tool `check_changes` report it as well, and with `gm check` in the [pre-commit hook](../reference/cli.md#gm-check) the commit is refused. If a branch with one was pushed, the [inbox](inbox.md) asks you to revoke it, since taking it out of the code no longer helps.

For a value that's made up, write `gittem-allow: credentials <why>` on the line or above it. If the repository has a `.gitleaks.toml`, its rules and allowlists apply. What is found, what only warns and what isn't covered is in the [reference](../reference/checks.md#credentials-in-a-change).

## Breaking changes to contracts

An API, a schema or an event has users the author of a change doesn't see. When a change breaks one, the agent that makes hears so right after the edit and again before it finishes, with who is affected and how to make the change without breaking them:

```text
$ gm check
  FAIL  contract-breaks  A change keeps the contracts others rely on  (1 violation)
        graph/schema.graphql:2  `Author.name` removed: used by web/author.graphql:3. Instead: keep the field, marked `@deprecated`, until no query selects it
```

gittem reads OpenAPI, AsyncAPI, JSON Schema, GraphQL and protobuf files, and the routes in code. Nothing needs to be set up. Adding an optional field, a type or an operation is never reported, and a change it can't judge is listed as unclear instead of failing.

If the break is meant, say so in the commit (`feat(api)!: …` or a `BREAKING CHANGE:` footer), or run `gm check --record contract-breaks` and commit the file it writes. Either way it isn't reported again.

**Contracts & APIs** (`/contracts`) in the GUI lists the project's contract files and what each worktree does to them. The rules for each format, and what isn't covered, are in the [reference](../reference/checks.md#breaking-changes-to-contracts).

How often is it right? On 895 merged commits of five public projects that touch a contract, it calls 110 breaking; read by hand, 106 are. Its rules were adjusted on those commits, so take a second set as the fairer number: of 200 commits of four other projects it called 16 breaking, and 12 were. The other four changed only a file named `_private_ui.yaml`, which it has since learned to treat as unclear.
