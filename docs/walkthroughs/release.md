# Ship a release with a changelog

A changelog is only useful if every change that matters is in it, with words users understand, and the version says what kind of release it is. This walkthrough follows one change from the branch to a published release: gittem works out what the change does to the public surface, the author (often an agent) writes the entry, CI checks it, and a person cuts the release. gittem's own repository works this way, so every file and output below is gittem's.

## Scenario

gittem is at 0.1.1, with 80 entries waiting in `.gittem/changes/`. An agent adds a hub route, `GET /api/changelog/pending`, on the branch `feat/changelog-pending`. It has to land with its changelog entry and a Conventional Commits message, pass CI, and go out in the next release, which you, the maintainer, cut and tag. Releases are cut by a person in this repository ([CONTRIBUTING.md](../../CONTRIBUTING.md#releases)).

## What you need first

- A hub with the repository and an agent connected: [Getting started](../guide/getting-started.md). The `gm changelog` commands also work without a hub.
- A `commit_message` check in `.gittem/checks.yaml` for the message checks ([checks reference](../reference/checks.md#kinds)).
- The files that carry the version under `release: files:` in `.gittem/project.yaml`. gittem lists three:

```yaml
# .gittem/project.yaml
release:
  files:
    - crates/gm/Cargo.toml
    - desktop/package.json
    - plugins/gemini/gemini-extension.json
```

## Steps

### 1. See what the change does to the public surface

After adding the route, the agent asks (MCP [`changelog`](../reference/mcp.md#changelog)):

```json
{"action": "diff"}
```

```json
{"base": "origin/main", "base_reason": "the default branch of `origin`", "head": "working tree",
 "files_changed": 1, "bump": "minor",
 "items": [{"change": "added", "kind": "route", "name": "http:GET /changelog/pending",
            "path": "crates/gm/src/hub/api.rs", "bump": "minor"}], …}
```

A person runs `gm changelog diff`:

```text
working tree against origin/main (4445cafb0, the default branch of `origin`): 1 files changed
  minor added   route      crates/gm/src/hub/api.rs  http:GET /changelog/pending
Version bump it asks for: minor
```

This comes from the code, not from commit messages: public declarations, HTTP routes, GraphQL fields and migrations, added, removed or changed. An added route asks for a minor version. A change that touches no public surface asks for nothing ([what a change does](../guide/changelog.md#what-a-change-does)).

### 2. Write the entry

The check tells the agent what's missing and drafts the entry:

```text
$ gm changelog check
changelog: the change adds to or changes the public surface but has no changelog entry

Start from this draft (edit the text to say what it means for users):
  gm changelog add -t added "Added `GET /changelog/pending`."
```

The draft names the route; the entry should say what users get. The agent writes it:

```json
{"action": "add", "type": "added", "scope": "api",
 "text": "`GET /api/changelog/pending` lists the entries waiting for the next release, for scripts that only need those."}
```

```json
{"written": ".gittem/changes/feat-changelog-pending.md"}
```

```markdown
---
type: added
scope: api
---
`GET /api/changelog/pending` lists the entries waiting for the next release, for scripts that only need those.
```

One file per branch, named after it, so two branches never conflict over `CHANGELOG.md`. A person writes the same with `gm changelog add -t added --scope api "…"`. Types are `added`, `changed`, `deprecated`, `removed`, `fixed` and `security` ([entries](../guide/changelog.md#entries)).

```text
$ gm changelog check
changelog: ok (1 entry for a minor-level change)
```

### 3. Check the commit message

Before committing, the agent checks its message (MCP [`check_changes`](../reference/mcp.md#check_changes)):

```json
{"message": "Added pending route"}
```

```json
{"ok": false,
 "problems": [{"check": "conventional-commits", "severity": "error",
               "problem": "the first line needs a type, an optional scope and a colon, e.g. `fix(hub): keep the token out of logs`"}],
 "hint": "Rewrite the message as `type(scope): description` (e.g. …) and check it again."}
```

It commits as `feat(api): list the entries waiting for a release`, which passes. People get the same check from the `commit-msg` hook gittem keeps in `.githooks/` (turn it on once per clone with `git config core.hooksPath .githooks`), or by hand:

```text
$ printf 'Added pending route\n' | gm check --message-file -
gm check: the commit message `Added pending route` doesn't follow the project's rules:
  FAIL  conventional-commits: the first line needs a type, an optional scope and a colon, e.g. `fix(hub): keep the token out of logs`
  Format: type(scope): description, e.g. `feat(cli): add gm base`. See https://www.conventionalcommits.org/en/v1.0.0/
```

### 4. CI checks the same

gittem's `.github/workflows/ci.yml` runs three steps in its "gittem checks" job, after working out `BASE` (the pull request's base branch, or what `main` was before a push):

```yaml
      - name: Enforced rules and commit messages
        run: ./target/debug/gm check --base "$BASE"
      # A squash merge turns the title into the commit message.
      - name: Pull request title
        if: github.event_name == 'pull_request'
        env:
          TITLE: ${{ github.event.pull_request.title }}
        run: printf '%s\n' "$TITLE" | ./target/debug/gm check --message-file -
      - name: Changelog entry
        if: github.event_name == 'pull_request'
        run: ./target/debug/gm changelog check --base "$BASE"
```

`gm check` checks every commit of the change against `conventional-commits`, along with the other enforced rules:

```text
gm check · 11 checks · change vs origin/main @ 4445cafb03 (asked for) · 2 changed files · 94.9 ms
…
ok    conventional-commits  …  1 commit since 4445cafb03
ok: 10 passed, 0 failed (0 error, 0 warn), 1 skipped
```

The checkout needs the history (`fetch-depth: 0`) to find the merge-base. See [the check](../guide/changelog.md#the-check).

### 5. A change that breaks callers

Suppose the same branch had also removed `GET /effects`. The diff then says `major removed route … http:GET /effects` and the check wants the entry to say whether callers break:

```text
$ gm changelog check
changelog: the change can break callers (removed route `http:GET /effects`): mark its entry `breaking: true`, or `breaking: false` if callers keep working
…
  gm changelog add -t changed --breaking "Changed `GET /effects`, `GET /changelog/pending`."
```

`--breaking` (`"breaking": true` for the tool) writes `breaking: true` in the entry; `--not-breaking` records that you looked and callers keep working, such as after a new optional parameter. An entry of type `removed` counts as saying so. Before 1.0, a breaking entry bumps the minor version, not the major one.

### 6. See what's waiting

Once the branch merges, its entry joins the others:

```text
$ gm changelog pending
changed    test: `gm test --affected` and `detect_changes` trace a change by symbol: …
fixed      test: `gm test --affected` counts the files a Playwright config's `testMatch` names …
…
added      api: `GET /api/changelog/pending` lists the entries waiting for the next release, for scripts that only need those.
81 entries; next version 0.2.0 (minor)
111 commits since v0.1.1: minor (0 not in the Conventional Commits form)
```

The last line reads the commits since the last tag as Conventional Commits and cross-checks them. A `feat!:` commit with no breaking entry, or `feat:` commits when the entries ask only for a patch, add a note here and in the release. The entries decide the version; the note says an entry is missing.

### 7. Cut the release, as a person

From an up-to-date `main`, look first:

```text
$ gm changelog release --dry-run
## [0.2.0] - 2026-12-20

### Added

- **test:** The test plan says why each test and command was selected, …
…
would write 0.2.0 (81 entries, minor bump)
would set the version in crates/gm/Cargo.toml: 0.1.1 -> 0.2.0
would set the version in desktop/package.json: 0.1.1 -> 0.2.0
would set the version in plugins/gemini/gemini-extension.json: 0.1.1 -> 0.2.0
would set the version in Cargo.lock: 0.1.1 -> 0.2.0
```

Then cut it:

```text
$ gm changelog release
…
wrote 0.2.0 (81 entries, minor bump)
set the version in crates/gm/Cargo.toml: 0.1.1 -> 0.2.0
…
Next: git add CHANGELOG.md .gittem/changes crates/gm/Cargo.toml desktop/package.json plugins/gemini/gemini-extension.json Cargo.lock && git commit -m "chore(release): v0.2.0" && git tag -a v0.2.0 -m "v0.2.0" && git push origin HEAD v0.2.0
```

`CHANGELOG.md` gets `## [0.2.0] - 2026-12-20` below `## [Unreleased]`, with Added, Changed and Fixed sections, breaking entries first in each. The compare links at the end move: `[Unreleased]` now compares from `v0.2.0`, and `[0.2.0]` compares `v0.1.1...v0.2.0`. The 81 entry files are deleted. `--version 0.2.0-rc.1` picks the version yourself.

Read the diff, then run the `Next:` commands yourself. An agent can preview with `{"action": "release", "flags": ["--dry-run"]}`, but the tag and the push stay with a person.

### 8. The tag publishes the release

The pushed tag starts `.github/workflows/release.yml`. Its first job runs `scripts/release/check-tag.sh`, which stops the release when the tag doesn't match gm's version or `CHANGELOG.md` has no section for it:

```text
tag v0.2.0, but crates/gm/Cargo.toml says 0.1.1: cut releases with `gm changelog release`, which sets both
CHANGELOG.md has no section for 0.2.0
```

Then it builds `gm` and `gittem` for Linux and macOS, x86_64 and arm64, checks each binary reports the version, and publishes the GitHub release "gittem 0.2.0" with the archives, `SHA256SUMS`, and the version's `CHANGELOG.md` section as its notes. A version with a `-`, such as `0.2.0-rc.1`, is published as a prerelease. A failed run can be repeated from the Actions tab with the same tag.

## In the GUI

**Codebase → Changelog** shows how many entries are **Waiting for release**, the bump they ask for under **Next version** (with how many are breaking), and whether **This checkout** is ok or needs an entry. **This checkout's change** lists what the change does to the public surface. Then come the entries, grouped by type, each with its file in `.gittem/changes/`. With no entries the page says **Nothing waiting**.

## What you used

| Tool or command | For | Feature | Reference |
|---|---|---|---|
| `changelog` `diff`, `gm changelog diff` | The public surface a change moves, and the bump | [What a change does](../guide/changelog.md#what-a-change-does) | [MCP](../reference/mcp.md#changelog), [CLI](../reference/cli.md#gm-changelog) |
| `changelog` `check` / `add`, `gm changelog check` / `add` | The entry a change needs | [Entries](../guide/changelog.md#entries), [The check](../guide/changelog.md#the-check) | [MCP](../reference/mcp.md#changelog), [CLI](../reference/cli.md#gm-changelog) |
| `gm changelog pending`, `gm changelog release` | What's waiting; cutting the version | [Releases](../guide/changelog.md#releases) | [CLI](../reference/cli.md#gm-changelog) |
| `check_changes` with `message`, `gm check --message-file -`, `commit_message` check | Conventional Commits | [Commit messages](../guide/changelog.md#commit-messages) | [MCP](../reference/mcp.md#check_changes), [CLI](../reference/cli.md#gm-check), [Checks](../reference/checks.md#kinds) |
| `release: files:` in `.gittem/project.yaml` | Where the version is set | [Releases](../guide/changelog.md#releases) | [CLI](../reference/cli.md#project-settings-gittemprojectyaml) |

## When things go differently

- **`gm changelog check` fails on a change users won't notice**, such as making a function public for a test. The check reads the code, so either keep the declaration private or write a short entry. Internal changes need none.
- **`pending` prints `invalid: …` and exits 1.** An entry has a bad front matter (an unknown `type`, say). Fix that file before releasing.
- **The release says commits ask for more than the entries**, such as "1 commit since v0.1.1 is marked breaking (`feat(api)!: …`), but no entry is: mark the entry `breaking: true`, or `breaking: false` if callers keep working". Fix the entry, then run the release again.
- **A file in `release: files:` has no version gittem can set.** The release stops before writing anything. Remove the file from the list, or give it a top-level `version`.
- **The tag was pushed before the release commit.** `check-tag.sh` fails with "tag v0.2.0, but crates/gm/Cargo.toml says 0.1.1". Delete the tag, run `gm changelog release`, and tag the release commit.
- **CI's changelog step fails on a pull request whose entry is in another branch.** Entries are per branch: the entry has to be in the pull request's own changes.
