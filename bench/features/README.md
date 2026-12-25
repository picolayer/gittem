# bench/features: new features on public repositories

Does a feature built and tested on one repository work on others? This harness runs gittem's newer features on 41 pinned public repositories in 12 languages (and five more for their history alone), and records what works, what doesn't, and how fast it is. Run it before calling a feature done, and add a check here for each new feature.

- [`run.py`](run.py): the harness. Python 3 standard library only.
- [`repos.json`](repos.json): the repositories, each pinned to a commit. Nine pins are the context benchmark's (`bench/context/data/r3/repos.json`); the rest were each default branch's tip on 2026-12-19 (17) or 2026-12-21 (24 more: web frameworks in Python, JavaScript, Go, Rust, Java, Kotlin, Ruby and PHP, and services such as gitea, mastodon and eShop).
- `results/` (generated locally, not committed): one JSON file per run and `latest.md`, the summary tables.
- [`history.py`](history.py) folds every run into [`history.jsonl`](history.jsonl) (committed: one line per run, check and repository, with the `gm` commit it ran) and writes [`HISTORY.md`](HISTORY.md) and the "How each feature improved" tables on [gittem.com/benchmarks](https://gittem.com/benchmarks/#over-time). Run it after a run, and commit all three.

## Run it

```sh
cargo build --release -p gm                         # the harness drives target/release/gm by default
python3 bench/features/run.py                       # every check on every repository (~10 min, ~3.5 GB)
python3 bench/features/run.py --repo django --feature breaks
python3 bench/features/run.py --feature ready --feature failures   # reads GitHub; needs `gh auth login` or GITHUB_TOKEN
python3 bench/features/run.py --summarize results/A.json results/B.json   # one summary from several runs
python3 bench/features/history.py                   # add the new runs to the history and the site
```

| option | what it does |
|---|---|
| `--repo NAME` | Only this repository. Repeatable. |
| `--feature F` | Only this check: `breaks`, `effects`, `resources`, `latency`, `routes`, `own-checks`, `setup`, `rules`, `code`, `incidents`, `notes`, `dropped`, `ci`, `env-import`, `references`, `deploys`, `build-caches`, `contracts`, `credentials`, `snapshots`, `similar`, `ready`, `failures`. Repeatable. |
| `--gm-commit SHA` | The commit `--gm` was built from, for the history. A binary inside this checkout is recorded as `HEAD`, with `+` when the tree has changes. |
| `--gm PATH` | The `gm` binary to drive. |
| `--work DIR` | Where clones and checkouts go (default `$GM_FEATURES_DIR`, else `$TMPDIR/gm-features`). Each run gets its own `run/<time>/` folder; clones under `src/` are reused. |
| `--jobs N` | Repositories at a time, one hub each (default 3). |
| `--summarize FILE...` | Only rebuild `results/latest.md` from saved results; a later file wins for the same check on the same repository. |

**Safe on a developer's machine.** Nothing runs a repository's own code: no test suites, no installs, no builds, no language servers. Hubs run with `GITTEM_DIAGNOSTICS=off`, and references come from the conflict report (`/api/code/elsewhere`), never `find_references`. Each repository gets its own hub on a port from 7440 to 7449, with its own `GITTEM_HOME` inside the work folder; the harness stops only the hubs it started. Clones are shallow (`--depth 1`) at the pin, and their `origin` points at the clone itself, so a hub on them never reaches GitHub. Only `ready` and `failures` read GitHub: a fresh shallow clone of the default branch's tip, about 10 GraphQL points per repository and a handful of REST calls in all.

## What each check asserts

**`breaks` (AS13: work that removes what other work starts using).** On a clone with two worktrees branched from `origin/<default>`:
1. It samples up to 120 non-test files from the hub's index and, for every symbol in them, whether removing the symbol's lines would be seen as removing a definition. The regexes are read from `crates/gm/src/hub/conflicts/breaks.rs` at run time, so this measures the shipped code ("removals detected").
2. It picks a function, class or type that is detected, defined once in the project, at least 6 letters long and used in another file; a second one like it; a name defined three or more times; and, where one exists, a defined-once name whose removal is *not* detected.
3. Worktree `gm-rm` deletes all of them. Worktree `gm-use` uses the first, the common one and the undetected one in an existing tracked file, and the second in a new file it doesn't add to git.
4. It asserts that `/api/conflicts` flags the first (and how long that takes), whether it flags the second (the untracked file), and that it leaves the common name out.
5. The default branch then gains a commit that uses the first. It asserts that `/api/code/elsewhere` from `gm-rm` lists both the `gm-use` worktree and "`origin/<default>` since you branched", and that the after-edit hook (`gm context hook`, a `PostToolUse` Edit in `gm-rm`) names the removed definition with both. An edit in `gm-use` that keeps every definition must say nothing about removals.

**`effects` (AS20: what a session leaves outside the repository).** Up to 400 shell commands from each repository: `run:` steps in `.github/workflows`, Makefile recipes, shell blocks in its Markdown, and `package.json` scripts. Each goes through the agent hook as a `PostToolUse` Bash call, and the hub's ledger (`/api/effects`) says what was recorded. `git push`, `gh pr create`, `gh issue create` and `gh release create` get the output they print on success, since what they did shows only there. The tables list what was flagged. A rough pattern list marks commands that look lasting but weren't flagged, and ones that look local but were. Those are for a person to judge, not a score.

**`resources` (C12: resources on demand).** The same commands as `effects`, each through the agent hook as a `PreToolUse` Bash call from its own session, on a hub whose `docker` resource is a fake engine: starting it creates a file, stopping it removes the file, and it lists nothing (`resources.yaml` in the hub's home). So the check never starts, stops or reads a real engine. `/api/resources` then says which sessions took a lease: those are the commands gittem read as needing the engine. The check asserts that the first one started the fake engine and was told so, and records the hook's time with and without a need. A rough pattern marks commands that look like they need an engine but took no lease, and ones that took a lease but don't look like it, for a person to judge.

**`latency`.** Cold index time and the hub's memory, then the context engine's answer times (`ms` from `/api/context`): session start, the after-edit answer for 8 files (first edit of each, then again), the stop, and the first conflict pass. Budget: the after-edit answer stays under 100 ms. The two largest repositories (vscode, kubernetes) run only `effects`, `latency` and `routes`. The clone's index is refreshed first (`git update-index --refresh`), as a person's own `git status` keeps it: the other checks edit and restore files, and gittem's reads take no optional locks, so a stale index would make every diff hash those files again (1.9 s on django).

**`routes`.** The HTTP routes the contracts pass reads (`gm index --contracts`), per language and file. Each must come from code that serves: none from a test, a fixture or an example. Where a repository is known to serve a route (prometheus `GET /query`, jellyfin `GET /auth/keys`, kubernetes `/metrics`), it must be found.

**`config`.** An older gittem's settings files (`project.yaml`, `checks.yaml`, `worktrees.yaml`), moved into `gittem.toml` with `gm config migrate`. The checks have to find the same things before and after, with every comment kept and nothing left over.

**`own-checks`.** The checks the repository already runs (R11). In a shared clone with a one-line change to its README, `gm check` without checks in `gittem.toml` lists them with `kind: command` drafts. `gm verify --plan` must add the pre-commit hooks on the changed files when the repository has them and no workflow runs them. Then the drafts are pasted into `.gittem/checks.yaml`: every one must parse, and the next plan must run each once (or CI already runs the same command), with the pre-commit hooks not run twice. Nothing is run: both are plans.

**`setup`.** Setup that has silently stopped working. `gm context check` runs on a shared clone as it is: any path it says no file matches must match none for `git ls-files` either. Then three faults are planted (a Claude rule for a folder that isn't there, one that uses Cursor's `globs:`, and a `core.hooksPath` that names a missing folder) next to healthy twins (a Claude rule for a real folder, a Cursor rule with `globs:`, and a full set of hooks). Each fault must be reported, and none of the twins. No hook is run.

**`build-caches`.** The compile and package caches of a repository's tools. `gm cache builds` must list one for every tool whose files git tracks (`Cargo.toml`, `go.mod`, `pnpm-lock.yaml`…, outside vendored code and test data) and no other, with advice exactly where a cache isn't shared between worktrees. It must leave the checkout as it was and turn nothing on.

**`rules`.** A rule switched on in old code. In a shared clone, a check forbids `TODO` and `FIXME`; the violations `gm check --record` writes per file must equal a scan of our own over the tracked text files. Recorded, the repository must pass. One more in a file must fail with that file only, none left in it must fail until `--shrink` lowers the count, and then pass. A second check whose path has a typo must be named as checking nothing, a wrong `invalid` example must fail the rule, and a `change_together` rule must stay quiet until a file is added without its pair.

**`code`.** Rules about the shape of code. The 13 rules of `code-rules.yml`, over ten languages, are added to a copy as its `sgconfig.yml`. `gm check --all` must find what `ast-grep scan` does, line by line (`cargo install ast-grep --version 0.51.4`; without it on the `PATH`, only the time is measured), outside what gm never checks: folders such as `build`, and files over 2 MB. The time is taken with and without the rules. In ktor four of 63 Kotlin findings are missed: gm reads Kotlin with another grammar, which fails on two of its files.

**`incidents`.** Lessons from incidents. Four write-ups are added to a copy, about code picked in it: a function named in one, a file in another, a fix linked by its pull request in the third, and no code in the last. `gm notes import --from incidents` must put the first three on that code and leave the last out, importing again must add nothing, and opening each file must show its lesson once in a session.

**`env-import`.** `gm secrets import` on a repository's example env files, where every variable set must be in the proposal, and on up to 60 of its scripts, where a proposal from one that never names a secret manager is a false one. It only reads.

**`notes`.** Notes on what is in many files. A scan of the copy picks a word (`TODO` or the like) and, where the repository has them, a package it imports, an environment variable it reads and a table it creates, and `gm notes add` puts a note on each. Opening up to six files the scan has for a name must show its note; three files without the name must not. The word's number of places must be the scan's, and the check `gm notes to-check` makes of it must be off and find the same lines, less those in folders checks never read (`vendor`, `build`).

**`dropped`.** Changes a merge would drop. In five repositories that merge pull requests with merge commits, the last 700 merged branches are judged as they were just before their merge. A scan with plain git finds the ones that delete or rewrite a file their base had changed since they started; `gm base` is asked about each of those and the 40 most recent others, and must name the same files. It's rare, so the share of branches asked about should stay well under 1%. This one clones those repositories with their history (about 400 MB).

**`ci`.** Gaps in CI. `gm ci check` reads each repository's own workflows, and every finding on the pinned commits was read by hand: the wrong ones are listed in `CI_FALSE` and counted. Then a workflow with four gaps is added to a copy (a filter that matches nothing, a branch name in a script, a job that never runs, a gate that passes on a failure): all four must be found, and nothing else.

**`migrations`.** Two migrations after the same one. In django, celery, mastodon and koel, the last migration of every folder is taken out of the base and added back by a branch: `gm base` may only name folders that have two ends at the pin, by a count of our own (django's tests keep some on purpose). Then two worktrees add one after the same migration and a third adds one elsewhere: the hub must report that pair and nothing else, and the after-edit hook must tell each side the other's name. Rails and Laravel run timestamped migrations in any order, so there nothing may be said.

**`generate`.** Two generators planted in django, gin, vite, mastodon and vscode, the one that reads the other's output declared first. An unrelated edit must ask for neither. A README edit must make `gm generate --check` name both and leave the tree as it was; `gm generate` must run them in order and leave nothing stale; and an output edited by hand must be the one file `gm check` names. The generators gittem recognizes in the repository itself are listed.

**`contracts`.** Breaking changes to contracts. The merged commits of five projects that touch their OpenAPI, GraphQL or protobuf files (the Temporal and OpenTelemetry APIs, saleor, immich and lakeFS) are each compared with their parent, as an agent's change would be. The table says how many break the contract. [`contracts.json`](contracts.json) has the ones read by hand against the diff: every break must still be found, and no commit that isn't one named, apart from the false alarms listed there with their reason. These repositories are cloned with part of their history (`since` in `repos.json`), and no other check runs on them.

**`credentials`.** Tokens, keys and passwords in a change. Each repository is read as if one change had added all of it, against an empty commit, which is far more text than any real change. [`credentials.json`](credentials.json) has every finding, read by hand: `true` for a real credential or one made to look exactly like it, a reason for a false alarm. A finding that isn't in it fails the check. Then a small change adds five credentials and eight look-alikes (the example key from AWS's documentation, a lockfile hash, a UUID and so on): the five must be found, and nothing else. The credentials are generated, so none is written in this repository.

**`similar`.** Issues that are there already. For each repository with at least three issues of the last 120 days that people closed as duplicates (up to 40), a hub reads its issues and pull requests from GitHub, and each duplicate is asked about as if it were about to be filed: only what has a lower number counts. It counts how often the original comes first or in the first three, how often it would be named without being asked, and how often gittem would speak on up to 40 recent issues nobody marked as duplicates. Some of those are duplicates all the same. An original the hub doesn't read (closed more than 90 days ago, or past the latest 3,000 open issues) counts as missed; a column says how many were read. A repository passes when gittem speaks on at most a tenth of the other issues: the share found is reported, with no mark to reach. The ranking was tuned on ruff, vite, helix, pydantic, excalidraw and gitea, so the other repositories say more about it. Reads GitHub with `gh`.

**`snapshots`.** Going back after a command that throws uncommitted work away. A checkout of each repository gets staged, unstaged, new and deleted files, and eight command lines run in it as an agent would run them: the hook before, the command, the hook after, which must say what is gone, then `gm worktree back`. Every file's bytes and mode, the index, `git status` and HEAD must be as they were, and undoing the way back must give the state after the command. The times are of the whole hook, process start included.

**`references`.** Up to six functions or methods per repository, sampled as `breaks` samples them (defined once, at least 6 letters, not in a test), through `gm tool find_references` from the clone. For each, the lines it lists under "Named in strings" must equal the lines a scan of our own finds: lines of tracked code files where a string literal is the name, alone or ending a dotted path, leaving out lock files (`package-lock.json`, `pnpm-lock.yaml` and `go.sum` too), minified, map and SVG files, and generated files by the index's rule. The lines under "Named outside code" must equal the scan's lines in templates, config and SQL that name it as a word, not joined to another by a hyphen (`normalize-url` isn't `normalize`). It records the answer's time and the callers named through a nested function. Then: `why` with a wrong argument must be refused; `check_changes`, with no checks file in any of these repositories, must not answer `ok: true`, and lists the checks it found; and the files of the index's languages with a line over 2,000 characters (all left out as minified before) against those the index leaves out now.

**`ready` (AS16).** The hub's own forge view lists open pull requests. For two that aren't drafts and one draft, it records `/api/ready`'s verdict next to GitHub's `mergeStateStatus` and `reviewDecision`. GitHub's merge state depends on who asks (`BLOCKED` often means only "you can't merge here"), so this is for reading side by side, not an oracle.

**`failures` (AS12).** `gm failures` on a branch one commit ahead of the default branch's tip. A test id CI never ran should come out `introduced` when every CI run on the base commit passed, and `unknown` otherwise. When the base's CI failed tests, the first three of those should come out `base`, with the run.

## Latest results

Run on 2026-12-19 and 2026-12-20. `breaks` is from gm at `e50863b` (jellyfin at `d4184d1`), `effects` and `resources` from `7fbca3b`, `latency` and `routes` from `de73805`, `own-checks` from `37e4036`, `references` from `c7e8c5f` and the commit after it, and `ready` and `failures` from the first run, at `9683864` (they read GitHub, and nothing they use has changed since). The tables are `results/latest.md`, made with `--summarize`, the later run winning.

### Breaks (AS13)

| repo | indexed files (languages sampled) | removals detected (sampled symbols) | flagged (use in a tracked file) | after | use in a new untracked file | elsewhere: worktree / base | after-edit names it | keep-edit silent | common name left out |
|---|---|---|---|---|---|---|---|---|---|
| prometheus | 776 (go 82%, typescript 13%, tsx 5%) | 1360/1391 (98%) | yes | 6.0 s | yes | yes / yes | yes | yes | yes |
| scikit-learn | 908 (python 100%) | 1915/2028 (94%) | yes | 6.0 s | yes | yes / yes | yes | yes | yes |
| django | 2986 (python 99%, javascript 1%) | 2276/2294 (99%) | yes | 6.0 s | yes | yes / yes | yes | yes | yes |
| tokio | 721 (rust 100%) | 1424/1534 (93%) | yes | 6.0 s | yes | yes / yes | yes | yes | yes |
| caddy | 429 (go 100%) | 1808/1841 (98%) | yes | 6.0 s | yes | yes / yes | yes | yes | yes |
| ruff | 3961 (rust 99%, python 1%, tsx 0%) | 1269/1470 (86%) | yes | 10.0 s | yes | yes / yes | yes | yes | yes |
| vue-core | 519 (typescript 85%, tsx 8%, javascript 7%) | 1126/1232 (91%) | yes | 6.0 s | yes | yes / yes | yes | yes | yes |
| docusaurus | 984 (typescript 74%, tsx 22%, javascript 4%) | 689/717 (96%) | yes | 4.0 s | yes | yes / yes | yes | yes | yes |
| gson | 0 (none) | 0 (not indexed) | skipped: no indexed symbols: the language isn't in gittem's code index | | | | | | |
| preact | 259 (javascript 70%, typescript 27%, tsx 3%) | 791/827 (96%) | yes | 6.0 s | yes | yes / yes | yes | yes | yes |
| jellyfin | 2138 (csharp 100%) | 1035/1114 (93%) | yes | 6.0 s | yes | yes / yes | yes | yes | yes |
| okhttp | 0 (none) | 0 (not indexed) | skipped: no indexed symbols: the language isn't in gittem's code index | | | | | | |
| jekyll | 3 (javascript 100%) | 8/10 (80%) | skipped: no detected definition that is defined once and used in another file | | | | | | |
| laravel | 3 (javascript 100%) | 4/4 (100%) | skipped: no detected definition that is defined once and used in another file | | | | | | |
| redis | 53 (python 97%, javascript 3%) | 218/219 (100%) | yes | 6.0 s | yes | yes / yes | yes | yes | yes |

### Effects (AS20)

| repo | commands | flagged | kinds | looks lasting, not flagged | looks local, flagged |
|---|---|---|---|---|---|
| prometheus | 150 | 8 | branch 1, container 2, install 5 | 2 | 0 |
| scikit-learn | 131 | 0 |  | 0 | 0 |
| django | 210 | 3 | install 4 | 0 | 0 |
| tokio | 115 | 2 | install 2 | 0 | 0 |
| caddy | 178 | 2 | branch 1, install 1 | 1 | 0 |
| vue-core | 70 | 0 |  | 0 | 0 |
| ruff | 360 | 20 | branch 2, github 1, install 13, pull_request 2, release 2 | 1 | 0 |
| docusaurus | 111 | 1 | install 1 | 0 | 0 |
| gson | 26 | 1 | branch 1 | 0 | 0 |
| preact | 65 | 0 |  | 0 | 0 |
| jellyfin | 66 | 1 | branch 1 | 0 | 0 |
| okhttp | 39 | 1 | install 1 | 0 | 0 |
| jekyll | 20 | 1 | branch 1 | 0 | 0 |
| laravel | 83 | 3 | background 1, install 4 | 0 | 0 |
| redis | 400 | 26 | background 1, install 65, release 1 | 0 | 0 |
| vscode | 400 | 4 | background 1, install 52 | 0 | 0 |
| kubernetes | 42 | 0 |  | 0 | 0 |

### Resources on demand (C12)

| repo | commands | need the engine | started for the first | hook with a need (p50 / max) | hook without (p50 / max) | looks like a need, missed | a need, doesn't look like one |
|---|---|---|---|---|---|---|---|
| scikit-learn | 131 | 0 | - | - | 10 / 72 ms | 0 | 0 |
| prometheus | 150 | 7 | yes | 17 / 396 ms | 10 / 96 ms | 0 | 0 |
| django | 210 | 0 | - | - | 10 / 42 ms | 0 | 0 |
| caddy | 178 | 0 | - | - | 10 / 102 ms | 0 | 0 |
| tokio | 115 | 0 | - | - | 10 / 25 ms | 0 | 0 |
| vue-core | 70 | 0 | - | - | 10 / 72 ms | 0 | 0 |
| docusaurus | 111 | 0 | - | - | 9 / 32 ms | 0 | 0 |
| preact | 65 | 0 | - | - | 10 / 38 ms | 0 | 0 |
| gson | 26 | 0 | - | - | 9 / 57 ms | 0 | 0 |
| jellyfin | 66 | 1 | yes | 378 / 378 ms | 9 / 51 ms | 0 | 0 |
| ruff | 360 | 5 | yes | 11 / 394 ms | 9 / 69 ms | 0 | 0 |
| okhttp | 39 | 0 | - | - | 9 / 11 ms | 0 | 0 |
| jekyll | 20 | 0 | - | - | 9 / 10 ms | 0 | 0 |
| laravel | 83 | 4 | yes | 10 / 356 ms | 10 / 23 ms | 0 | 0 |
| redis | 400 | 0 | - | - | 9 / 31 ms | 0 | 0 |
| vscode | 400 | 0 | - | - | 9 / 60 ms | 0 | 0 |
| kubernetes | 42 | 0 | - | - | 9 / 15 ms | 0 | 0 |

### Latency

| repo | files | symbols | index | hub ready | RSS | session start | edited, first (p50 / max) | edited, again (p50 / max) | stop | first conflict pass |
|---|---|---|---|---|---|---|---|---|---|---|
| scikit-learn | 908 | 15224 | 546 ms | 1.0 s | 133 MB | 153 ms | 8 / 33 ms | 0 / 0 ms | 102 ms | 4.0 s |
| prometheus | 776 | 9722 | 507 ms | 1.0 s | 131 MB | 172 ms | 8 / 35 ms | 0 / 0 ms | 108 ms | 4.0 s |
| django | 2986 | 47160 | 1465 ms | 2.1 s | 236 MB | 272 ms | 6 / 28 ms | 0 / 0 ms | 248 ms | 3.0 s |
| tokio | 721 | 8707 | 191 ms | 0.5 s | 89 MB | 124 ms | 6 / 29 ms | 0 / 0 ms | 80 ms | 5.1 s |
| caddy | 429 | 5419 | 166 ms | 0.5 s | 83 MB | 116 ms | 7 / 29 ms | 0 / 0 ms | 73 ms | 5.0 s |
| vue-core | 519 | 4897 | 206 ms | 0.5 s | 64 MB | 181 ms | 7 / 44 ms | 0 / 0 ms | 80 ms | 5.1 s |
| ruff | 3961 | 31373 | 548 ms | 1.0 s | 185 MB | 249 ms | 12 / 79 ms | 0 / 1 ms | 157 ms | 4.0 s |
| docusaurus | 984 | 3492 | 137 ms | 0.5 s | 75 MB | 249 ms | 9 / 37 ms | 0 / 0 ms | 198 ms | 5.1 s |
| gson | 0 | 0 | 16 ms | 0.5 s | 25 MB | 125 ms | None / None ms | None / None ms | 5 ms | 5.1 s |
| preact | 259 | 3231 | 68 ms | 0.5 s | 65 MB | 112 ms | 6 / 28 ms | 0 / 0 ms | 65 ms | 5.0 s |
| jellyfin | 2138 | 17551 | 468 ms | 1.0 s | 159 MB | 147 ms | 6 / 35 ms | 0 / 0 ms | 91 ms | 4.0 s |
| okhttp | 0 | 0 | 37 ms | 0.5 s | 25 MB | 137 ms | None / None ms | None / None ms | 4 ms | 5.0 s |
| jekyll | 3 | 10 | 27 ms | 0.5 s | 31 MB | 122 ms | 30 / 30 ms | 0 / 0 ms | 69 ms | 5.0 s |
| laravel | 3 | 4 | 40 ms | 0.5 s | 28 MB | 128 ms | 27 / 27 ms | 0 / 0 ms | 93 ms | 5.0 s |
| redis | 53 | 434 | 36 ms | 0.5 s | 50 MB | 119 ms | 6 / 27 ms | 0 / 0 ms | 67 ms | 5.0 s |
| vscode | 15844 | 259045 | 6376 ms | 7.7 s | 1660 MB | 1508 ms | 22 / 54 ms | 0 / 0 ms | 1328 ms | 0.0 s |
| kubernetes | 13775 | 147322 | 3749 ms | 5.1 s | 866 MB | 488 ms | 7 / 33 ms | 0 / 0 ms | 476 ms | 0.0 s |

### Routes

| repo | routes (by language) | files with most | known route found | from a test or example | contracts pass |
|---|---|---|---|---|---|
| prometheus | 58 (go 58) | `web/api/v1/api.go` 39; `web/web.go` 19 | `http:GET /query`: yes | none | 32 ms |
| scikit-learn | 0 (-) | - | - | none | 36 ms |
| django | 0 (-) | - | - | none | 1058 ms |
| tokio | 0 (-) | - | - | none | 16 ms |
| caddy | 0 (-) | - | - | none | 15 ms |
| vue-core | 0 (-) | - | - | none | 15 ms |
| ruff | 0 (-) | - | - | none | 82 ms |
| docusaurus | 0 (-) | - | - | none | 496 ms |
| gson | 0 (-) | - | - | none | 8 ms |
| preact | 0 (-) | - | - | none | 9 ms |
| jellyfin | 375 (cs 375) | `Jellyfin.Api/Controllers/LiveTvController.cs` 38; `Jellyfin.Api/Controllers/LibraryController.cs` 23 | `http:GET /auth/keys`: yes | none | 101 ms |
| okhttp | 0 (-) | - | - | none | 20 ms |
| jekyll | 0 (-) | - | - | none | 12 ms |
| laravel | 0 (-) | - | - | none | 26 ms |
| redis | 0 (-) | - | - | none | 10 ms |
| vscode | 3 (ts 3) | `extensions/copilot/src/extension/chatSessions/copilotcli/vscode-node/inProcHttpServer.ts` 3 | - | none | 807 ms |
| kubernetes | 20 (go 20) | `staging/src/k8s.io/apiserver/pkg/server/routes/debugsocket.go` 6; `cmd/kube-proxy/app/server.go` 2 | `http:ANY /metrics`: yes | none | 591 ms |

### Own checks (R11)

### References

| repo | find_references p50 | string uses listed / scanned | outside code listed / scanned | answers with qualified callers | wrong argument refused | check_changes without config | long-line files / minified now |
|---|---|---|---|---|---|---|---|
| prometheus | 0.51 s | 0 / 0 | 0 / 0 | 4 of 6 | yes | ok: None; golangci-lint, scripts/check-go-mod-version.sh | 1 / 0 |
| scikit-learn | 0.52 s | 0 / 0 | 0 / 0 | 1 of 6 | yes | ok: None; pre-commit hooks | 2 / 0 |
| django | 0.44 s | 0 / 0 | 7 / 7 | 3 of 6 | yes | ok: None; pre-commit hooks, scripts/check_migrations.py, scripts/verify_release.sh | 4 / 0 |
| caddy | 0.29 s | 0 / 0 | 1 / 1 | 4 of 6 | yes | ok: None; pre-commit hooks, golangci-lint | 1 / 1 |
| tokio | 0.54 s | 4 / 4 | 0 / 0 | 3 of 6 | yes | ok: None; clippy | 0 / 0 |
| vue-core | 0.24 s | 4 / 4 | 0 / 0 | 2 of 6 | yes | ok: None; package.json `lint`, package.json `check`, scripts/verify-commit.js, scripts/verify-treeshaking.js | 0 / 0 |
| preact | 0.18 s | 0 / 0 | 0 / 0 | 2 of 6 | yes | ok: None; package.json `lint`, package.json `format:check` | 0 / 0 |
| docusaurus | 0.48 s | 3 / 3 | 0 / 0 | 1 of 6 | yes | ok: None; package.json `lint` | 3 / 0 |
| gson | – | 0 / 0 | 0 / 0 | 0 of 0 | yes | ok: None; none found | 0 / 0 |
| jellyfin | 0.21 s | 1 / 1 | 0 / 0 | 6 of 6 | yes | ok: None; none found | 0 / 0 |
| okhttp | – | 0 / 0 | 0 / 0 | 0 of 0 | yes | ok: None; none found | 0 / 0 |
| laravel | – | 0 / 0 | 0 / 0 | 0 of 0 | yes | ok: None; none found | 1 / 0 |
| ruff | 0.92 s | 1 / 1 | 0 / 0 | 2 of 6 | yes | ok: None; pre-commit hooks, ruff, clippy, scripts/check_docs_formatted.py, scripts/check_ecosystem.py | 2 / 0 |
| jekyll | 0.87 s | 0 / 0 | 2 / 2 | 0 of 6 | yes | ok: None; none found | 2 / 2 |
| redis | 0.34 s | 0 / 0 | 0 / 0 | 5 of 6 | yes | ok: None; none found | 0 / 0 |
| vscode | 2.19 s | 1 / 1 | 0 / 0 | 5 of 6 | yes | ok: None; none found | 49 / 5 |
| kubernetes | 1.54 s | 0 / 0 | 0 / 0 | 2 of 6 | yes | ok: None; make lint | 20 / 0 |

Times are with gm at `c7e8c5f` plus the lock-file and hyphen fix that follows it. The string search costs 0.4–0.5 s on the largest repositories (vscode, kubernetes). gson and okhttp are Java, and laravel PHP, which the index doesn't read.

### Ready (AS16) and failures (AS12)

| repo | tip | PR | gittem says | GitHub merge state / review |
|---|---|---|---|---|
| django | 75c3564 | #22506 | #22506 is ready to merge | BLOCKED / - |
| django | 75c3564 | #22496 | #22496 is ready to merge | BLOCKED / - |
| django | 75c3564 | #22447 | #22447 isn't ready: it's a draft: mark it ready for review (`gh pr ready 22447`) | BLOCKED / - (draft) |
| prometheus | 032e10b | #20019 | #20019 isn't ready: it conflicts with `main`: rebase or merge it | DIRTY / REVIEW_REQUIRED |
| prometheus | 032e10b | #20052 | #20052 isn't ready yet: waiting for the approving review GitHub requires | BLOCKED / REVIEW_REQUIRED |
| prometheus | 032e10b | #20015 | #20015 isn't ready: it conflicts with `main`: rebase or merge it | DIRTY / REVIEW_REQUIRED (draft) |
| ruff | a93ee3b | #31933 | #31933 isn't ready yet: waiting for CI (Compute memory usage diff, analyze-shards (1), car | BLOCKED / - |
| ruff | a93ee3b | #32098 | #32098 is ready to merge | CLEAN / - |
| ruff | a93ee3b | #32101 | #32101 isn't ready: CI failed on `731740b`: all required checks passed | BLOCKED / - (draft) |
| vue-core | c4718f1 | #16196 | #16196 isn't ready: CI failed on `517adcb`: test / lint-and-test-dts, continuous-release | UNSTABLE / - |
| vue-core | c4718f1 | #15077 | #15077 isn't ready: CI failed on `0bf24cb`: test / unit-test, upload, test / unit-test-win | UNSTABLE / - |
| vue-core | c4718f1 | #16736 | #16736 isn't ready: it's a draft: mark it ready for review (`gh pr ready 16736`) | UNSTABLE / - (draft) |
| jellyfin | 6d6fd2e | #18846 | #18846 isn't ready yet: waiting for the approving review GitHub requires | BLOCKED / REVIEW_REQUIRED |
| jellyfin | 6d6fd2e | #18833 | #18833 isn't ready yet: waiting for the approving review GitHub requires | BLOCKED / REVIEW_REQUIRED |
| jellyfin | 6d6fd2e | #18982 | #18982 isn't ready: CI failed on `8ae275d`: format-check, run-tests (windows-latest), ABI  | BLOCKED / REVIEW_REQUIRED (draft) |

| repo | base CI at the base commit | a test CI never failed | a test the base's CI failed |
|---|---|---|---|
| django | Tests success, Linters success, Check migrations success, Docs success | `introduced` (CI passed on the base commit `75c3564` (`Tests` and the rest); not run) | - |
| prometheus | Scorecards supply-chain security success, govulncheck success, buf.build success, CI failure | `unknown` | `base` (CI on `main` failed it: `CI` at `032e10b` (2026-12-18)) |
| ruff | CI success, Sync ruff-dev success, Sync ruff-security success | `introduced` (CI passed on the base commit `a93ee3b` (`CI` and the rest); not run on) | - |
| vue-core | ci success, size data success | `introduced` (CI passed on the base commit `c4718f1` (`ci` and the rest); not run on) | - |
| jellyfin | OpenAPI Publish success, Format success, Merge Conflict Labeler success, CodeQL success | `introduced` (CI passed on the base commit `6d6fd2e` (`OpenAPI Publish` and the rest) | - |

## What these results say

**References (from the second field report):**
- The strings `find_references` lists matched a scan of our own on every repository: 14 lines over 84 symbols. So did the lines it lists in templates, config and SQL: 10, from django's `{% spaceless %}` tag in its templates, caddy's `.OriginalReq` in a template and jekyll's docs config. A first run listed 107 for preact's `normalize`, 97 of them lines of `package-lock.json` naming `normalize-url`; lock files and hyphenated names are left out since.
- A wrong argument was refused on all 17.
- No repository has a checks file, and `check_changes` answered `ok: null` on each. It found the repository's own checks on 10: pre-commit hooks, golangci-lint, ruff, clippy, package lint scripts, `make lint` and check scripts such as django's `scripts/check_migrations.py`.
- 85 files with a line over 2,000 characters were all left out of the index as minified before. 8 still are, in vscode, caddy and jekyll: JavaScript or TypeScript made mostly of long lines.

**Works across languages:**
- On every repository whose code gittem indexes, a definition removed in one worktree and used in another was flagged within 4–10 s: Python, Go, Rust, TypeScript, JavaScript and C#, and Python scripts in a C repository. That holds for a use in an edited tracked file and for one in a new file not yet added to git.
- Removals of 86–100% of sampled definitions are seen on each repository with more than a handful of files (94.8% over all of them). Most of what's left is by design: names under 4 letters, which are never flagged; locals inside function bodies; C# constructors, whose name is the class's.
- A name defined three or more times was never flagged.
- Both "elsewhere" sources were found, and the after-edit hook named them.
- An edit that kept every definition said nothing.
- The after-edit answer stayed under 100 ms everywhere: 6–12 ms median (22 ms on vscode) and 79 ms worst for a file's first edit. That includes vscode (15,844 files, 259,045 symbols) and kubernetes (13,775 files).
- The session start takes 112–272 ms and the stop 65–248 ms on every repository but the two largest. On kubernetes they take 488 and 476 ms.
- `effects` flagged 73 of 2,466 commands and none that only change the checkout. The 4 that look lasting and aren't flagged are right not to be: `git push --delete` undoes a push, `npm publish --dry-run`, an `echo`, and a `go install` of a whole package tree, which names no one binary.
- `resources` read 17 of 2,466 commands as needing the container engine: `docker run`, `docker build`, `docker volume`, `docker buildx`, `docker exec` and `docker restart` from documentation and CI, on four repositories. No other command names an engine as the program it runs: the two other mentions are `echo`s of the word. The first one started the fake engine and was told so; that hook took 356–396 ms, most of it the engine's start. Once it ran, a command that needs it costs about the same as one that doesn't: 10–17 ms median.
- `routes` found prometheus's API (58 routes from its own router), jellyfin's 375 ASP.NET routes and kubernetes' `/metrics` endpoints, and none from a test, a fixture or an example.
- `own-checks` drafted a `kind: command` check for every check found, on 10 of 17 repositories, and every draft parsed. `gm verify --plan` added the pre-commit hooks on scikit-learn, caddy and django, whose workflows don't run them, and not on ruff, whose CI does. Pasted, every draft ran once, or was already a CI step.
- `failures` matched GitHub on all five repositories: prometheus's red `main` gave `base` for the test its CI failed.
- `ready` agreed with GitHub where GitHub's answer doesn't depend on the viewer: conflicts, drafts, required reviews, and the one `CLEAN` pull request.

**Fixed after the first run** (each with tests; see `.gittem/changes/`):

| found | before | after |
|---|---|---|
| A use in a new, uncommitted file was never seen: the conflict report knew untracked files only by path | 0 of 10 repositories | 11 of 11 |
| C# definitions were never detected: the patterns didn't allow modifiers first, and methods have no keyword | 0% on jellyfin | 61%, then 93% with properties, interface members and tuple returns |
| Rust `const fn`, `unsafe fn` and `extern "C" fn` (`pub const fn new` read as the name `fn`); TypeScript `abstract class`; capitalised constants | django 86%, tokio 86%, ruff 81%, redis 76% | 96%, 88%, 83%, 86% |
| Definitions each language writes its own way: Python module variables, Go `const (`/`var (`/`type (` blocks, JavaScript and TypeScript methods and class fields, nested type aliases, Rust `macro_rules!` and `impl` constants | scikit-learn 52%, vue-core 76%, docusaurus 79%, preact 74%, redis 86%, caddy 84% | 94%, 91%, 96%, 96%, 100%, 98% |
| A Go constant continued in a `const (` block without a value (`\tCategoryMarkup`, after an `iota`) read like an embedded struct field: lines are now read with the top-level line they're under | hugo's constants 52% | 100% (hugo 72% → 76% overall; the rest is JavaScript it ships minified) |
| HTTP routes were read only from Python and C#, and from test files too (ruff's FastAPI lint fixtures counted as 68 routes) | 0 in Rust, JavaScript or Go | axum, actix, Rocket, Express, Fastify, Hono, Koa, NestJS, Next.js, net/http, gin, echo, chi, gorilla, fiber; none from tests |
| Hooks asked git for the same refs up to nine times per answer; the stop ran a full docs check and walked every file for checks that weren't configured | session start 311–1102 ms, stop 114–1392 ms; kubernetes 726 and 1621 ms | 112–272 ms, 65–248 ms; kubernetes 488 and 476 ms |
| `resources` and `effects`: a command after a shell keyword (`until docker exec … ; do sleep 1; done`, in Laravel's CI) read as a command named `until` | laravel 3 of 4 | 4 of 4 |
| `effects`: a trailing `# comment` read as arguments (`uv tool install ruff@latest  # Install Ruff globally.` was five installs) | | one install |
| `effects`: `gh pr merge --squash X` recorded as "merged pull request --squash" | | the pull request |
| `effects`: system package installs, `npm publish`, `gh release upload`, `go install ./cmd/x` not recognized; installs through `xargs`, retry scripts and `case` arms | 37 lasting commands unflagged | 4, all right not to be |
| `ready`: check names unquoted ("CI failed on `731740b`: all required checks passed" for a required check of that name) | | in backticks |
| `failures`: `introduced` from CI alone assumed CI ran the test | | says so, and points to `--baseline` |

**Still open** (in the [roadmap](../../docs/spec/09-roadmap.md)):

1. **guava's `breaks` end-to-end check is skipped:** its `android/` folder mirrors the main tree, so nearly every name is defined twice and the check finds none defined once to remove. Its per-line detection (91%) still counts.
2. **Minified JavaScript:** a bundle with many functions on one line (hugo ships some) is read for one definition a line at most. Functions kept in locals inside function bodies are left out by design.
3. **Routes:** a prefix added where another file mounts a router is known only within the same file.
4. **ready:** on repositories with no required checks (vue-core), any failing check makes a pull request "not ready", where GitHub says `UNSTABLE` (mergeable). That is the documented default; a `ready:` block in `.gittem/project.yaml` changes it.
5. **latency on the largest repositories:** each session start and stop asks git for untracked files. On vscode that's about 0.35 s once the hub has settled, and 1.3–1.5 s while its first passes still run (the table's numbers are from right after "ready").
6. Without the output, `git push` and `gh pr create` aren't recorded (by design: the number and the branch come from the output).

## Caveats

- Shallow clones at a pin: no history, so nothing here measures behaviour that depends on history (blame, hotspots, flaky-test history).
- `breaks` uses deliberately made edits (whole definitions removed, one-line uses added), not real pull request pairs. It shows the mechanism works per language; precision on real changes is in the conflict benchmark ([bench/context](../context/README.md)).
- `effects` replays commands from CI and documentation with empty output (or a sample success output for the four commands above). It doesn't run them, so effects read from a command's real output aren't covered.
- `ready` and `failures` read live GitHub state, which changes by the hour; rerun before quoting.
- Everything ran on one laptop, three repositories at a time.
