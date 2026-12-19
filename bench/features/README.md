# bench/features: new features on public repositories

Does a feature built and tested on one repository work on others? This harness runs gittem's newer features on 17 pinned public repositories in 11 languages, and records what works, what doesn't, and how fast it is. Run it before calling a feature done, and add a check here for each new feature.

- [`run.py`](run.py): the harness. Python 3 standard library only.
- [`repos.json`](repos.json): the repositories, each pinned to a commit. Nine pins are the context benchmark's (`bench/context/data/r3/repos.json`); the rest were each default branch's tip on 2026-12-19.
- `results/` (generated locally, not committed): one JSON file per run and `latest.md`, the summary tables.

## Run it

```sh
cargo build --release -p gm                         # the harness drives target/release/gm by default
python3 bench/features/run.py                       # every check on every repository (~10 min, ~3.5 GB)
python3 bench/features/run.py --repo django --feature breaks
python3 bench/features/run.py --feature ready --feature failures   # reads GitHub; needs `gh auth login` or GITHUB_TOKEN
python3 bench/features/run.py --summarize results/A.json results/B.json   # one summary from several runs
```

| option | what it does |
|---|---|
| `--repo NAME` | Only this repository. Repeatable. |
| `--feature F` | Only this check: `breaks`, `effects`, `latency`, `ready`, `failures`. Repeatable. |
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

**`latency`.** Cold index time and the hub's memory, then the context engine's answer times (`ms` from `/api/context`): session start, the after-edit answer for 8 files (first edit of each, then again), the stop, and the first conflict pass. Budget: the after-edit answer stays under 100 ms. The two largest repositories (vscode, kubernetes) run only `effects` and `latency`.

**`ready` (AS16).** The hub's own forge view lists open pull requests. For two that aren't drafts and one draft, it records `/api/ready`'s verdict next to GitHub's `mergeStateStatus` and `reviewDecision`. GitHub's merge state depends on who asks (`BLOCKED` often means only "you can't merge here"), so this is for reading side by side, not an oracle.

**`failures` (AS12).** `gm failures` on a branch one commit ahead of the default branch's tip. A test id CI never ran should come out `introduced` when every CI run on the base commit passed, and `unknown` otherwise. When the base's CI failed tests, the first three of those should come out `base`, with the run.

## Latest results

Run on 2026-12-19, gm 0.1.1 at commit 9683864. The tables are `results/latest.md` from three runs: the local checks, `ready` and `failures`, then `effects` with sample outputs.

### Breaks (AS13)

| repo | indexed files (languages sampled) | removals detected (sampled symbols) | flagged (use in a tracked file) | after | use in a new untracked file | elsewhere: worktree / base | after-edit names it | keep-edit silent | common name left out |
|---|---|---|---|---|---|---|---|---|---|
| scikit-learn | 908 (python 100%) | 1022/2028 (50%) | yes | 4.0 s | **no** | yes / yes | yes | yes | yes |
| prometheus | 776 (go 82%, typescript 13%, tsx 5%) | 1181/1391 (85%) | yes | 6.0 s | **no** | yes / yes | yes | yes | yes |
| django | 2986 (python 99%, javascript 1%) | 1983/2294 (86%) | yes | 6.0 s | **no** | yes / yes | yes | yes | yes |
| caddy | 430 (go 100%) | 1596/1908 (84%) | yes | 6.0 s | **no** | yes / yes | yes | yes | yes |
| tokio | 721 (rust 100%) | 1313/1534 (86%) | yes | 4.0 s | **no** | yes / yes | yes | yes | yes |
| ruff | 3961 (rust 99%, python 1%, tsx 0%) | 1196/1470 (81%) | yes | 10.1 s | **no** | yes / yes | yes | yes | yes |
| vue-core | 519 (typescript 85%, tsx 8%, javascript 7%) | 935/1232 (76%) | yes | 6.0 s | **no** | yes / yes | yes | yes | yes |
| docusaurus | 984 (typescript 74%, tsx 22%, javascript 4%) | 570/717 (79%) | yes | 6.0 s | **no** | yes / yes | yes | yes | yes |
| jellyfin | 2138 (csharp 100%) | 0/1114 (0%) | skipped: no detected definition that is defined once and used in another file | | | | | | |
| gson | 0 (none) | 0 (not indexed) | skipped: no indexed symbols: the language isn't in gittem's code index | | | | | | |
| preact | 259 (javascript 70%, typescript 27%, tsx 3%) | 612/827 (74%) | yes | 6.0 s | **no** | yes / yes | yes | yes | yes |
| okhttp | 0 (none) | 0 (not indexed) | skipped: no indexed symbols: the language isn't in gittem's code index | | | | | | |
| jekyll | 3 (javascript 100%) | 8/10 (80%) | skipped: no detected definition that is defined once and used in another file | | | | | | |
| laravel | 3 (javascript 100%) | 2/4 (50%) | skipped: no detected definition that is defined once and used in another file | | | | | | |
| redis | 53 (python 97%, javascript 3%) | 167/219 (76%) | yes | 6.0 s | **no** | yes / yes | yes | yes | yes |

### Effects (AS20)

| repo | commands | flagged | kinds | looks lasting, not flagged | looks local, flagged |
|---|---|---|---|---|---|
| scikit-learn | 131 | 0 |  | 0 | 0 |
| prometheus | 150 | 7 | branch 1, container 2, install 4 | 3 | 0 |
| django | 210 | 1 | install 1 | 2 | 0 |
| tokio | 115 | 1 | install 1 | 1 | 0 |
| caddy | 178 | 2 | branch 1, install 1 | 1 | 0 |
| ruff | 360 | 16 | branch 2, github 1, install 14, pull_request 2, release 1 | 2 | 0 |
| vue-core | 70 | 0 |  | 0 | 0 |
| docusaurus | 111 | 1 | install 1 | 0 | 0 |
| jellyfin | 66 | 1 | branch 1 | 0 | 0 |
| gson | 26 | 1 | branch 1 | 0 | 0 |
| preact | 65 | 0 |  | 0 | 0 |
| okhttp | 39 | 0 |  | 1 | 0 |
| jekyll | 20 | 1 | branch 1 | 0 | 0 |
| laravel | 83 | 1 | background 1 | 2 | 0 |
| redis | 400 | 1 | background 1 | 22 | 0 |
| vscode | 400 | 1 | background 1 | 3 | 0 |
| kubernetes | 42 | 0 |  | 0 | 0 |

### Latency

| repo | files | symbols | index | hub ready | RSS | session start | edited, first (p50 / max) | edited, again (p50 / max) | stop | first conflict pass |
|---|---|---|---|---|---|---|---|---|---|---|
| scikit-learn | 908 | 15224 | 592 ms | 1.0 s | 140 MB | 1061 ms | 7 / 39 ms | 0 / 0 ms | 276 ms | 3.0 s |
| prometheus | 776 | 9722 | 582 ms | 1.0 s | 121 MB | 733 ms | 7 / 48 ms | 0 / 0 ms | 252 ms | 3.0 s |
| django | 2986 | 47160 | 773 ms | 1.5 s | 244 MB | 1002 ms | 6 / 31 ms | 0 / 0 ms | 517 ms | 2.0 s |
| tokio | 721 | 8707 | 283 ms | 0.5 s | 46 MB | 697 ms | 7 / 50 ms | 0 / 0 ms | 203 ms | 4.0 s |
| caddy | 429 | 5419 | 193 ms | 0.5 s | 36 MB | 677 ms | 7 / 29 ms | 0 / 0 ms | 148 ms | 4.0 s |
| ruff | 3961 | 31373 | 738 ms | 1.0 s | 197 MB | 1102 ms | 7 / 30 ms | 0 / 0 ms | 503 ms | 3.0 s |
| vue-core | 519 | 4897 | 140 ms | 0.5 s | 36 MB | 344 ms | 6 / 29 ms | 0 / 0 ms | 142 ms | 5.0 s |
| docusaurus | 984 | 3492 | 139 ms | 0.5 s | 74 MB | 1033 ms | 8 / 44 ms | 0 / 0 ms | 551 ms | 3.0 s |
| jellyfin | 2138 | 17551 | 548 ms | 1.0 s | 156 MB | 656 ms | 6 / 28 ms | 0 / 0 ms | 289 ms | 4.0 s |
| gson | 0 | 0 | 19 ms | 0.5 s | 24 MB | 312 ms | None / None ms | None / None ms | 4 ms | 5.0 s |
| preact | 259 | 3231 | 65 ms | 0.5 s | 65 MB | 311 ms | 6 / 27 ms | 0 / 0 ms | 114 ms | 5.0 s |
| okhttp | 0 | 0 | 30 ms | 0.5 s | 20 MB | 422 ms | None / None ms | None / None ms | 7 ms | 5.0 s |
| jekyll | 3 | 10 | 26 ms | 0.5 s | 22 MB | 384 ms | 32 / 32 ms | 0 / 0 ms | 203 ms | 5.0 s |
| laravel | 3 | 4 | 33 ms | 0.5 s | 28 MB | 910 ms | 84 / 84 ms | 0 / 0 ms | 1392 ms | 3.0 s |
| redis | 53 | 434 | 31 ms | 0.5 s | 50 MB | 477 ms | 6 / 29 ms | 0 / 0 ms | 215 ms | 4.0 s |
| vscode | 15844 | 259045 | 5917 ms | 7.2 s | 1460 MB | 938 ms | 7 / 30 ms | 0 / 0 ms | 1714 ms | 0.0 s |
| kubernetes | 13775 | 147322 | 3311 ms | 4.5 s | 899 MB | 726 ms | 7 / 33 ms | 0 / 0 ms | 1621 ms | 0.0 s |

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

**Works across languages:**
- On every repository whose code gittem indexes, a definition removed in one worktree and used in an edited tracked file of another was flagged within 4–10 s. Those were Python, Go, Rust, TypeScript, JavaScript and Python scripts in a C repository.
- A name defined three or more times was never flagged.
- Both "elsewhere" sources were found, and the after-edit hook named them.
- An edit that kept every definition said nothing.
- The after-edit answer stayed under 100 ms everywhere: 6–8 ms median and 50 ms worst for a file's first edit (84 ms on laravel's tiny index). That includes vscode (15,844 files, 259,045 symbols) and kubernetes (13,775 files).
- `failures` matched GitHub on all five repositories: prometheus's red `main` gave `base` for the test its CI failed.
- `ready` agreed with GitHub where GitHub's answer doesn't depend on the viewer: conflicts, drafts, required reviews, and the one `CLEAN` pull request.

**Gaps found:**

1. **A use in a new, uncommitted file is never seen** (0 of 10 repositories). The conflict report records untracked files by path with "unknown content" and never reads their lines, so the names they use aren't collected. An agent's new module is untracked until it commits. Code: `crates/gm/src/hub/conflicts.rs`, the `ls-files --others` loop.
2. **C# definitions are never detected** (0 of 1,114 sampled on jellyfin). The regexes don't allow the modifiers C# puts first (`public`, `private`, `internal`, `static`, `sealed`, `abstract`, `partial`, `override`, `async`), and methods have no keyword. So C# is indexed but `breaks` can't fire.
3. **Other definitions missed, by language:**
   - Python module-level variables and constants (`DEFAULT_TIMEOUT = 30`): 0 of 1,365.
   - Go `const`/`var`/`type` declared inside a `const ( … )` block: 17–30%.
   - TypeScript `type` aliases that aren't at the top level, and class methods (0%).
   - Rust `const fn`, `unsafe fn`, `extern "C" fn`, and `pub const fn`, where the name is read as `fn`.
   - `macro_rules!`.
   - Python methods, functions and classes; Go functions and methods; and Rust structs and enums are all at 100%.
4. **Java, Kotlin, Ruby, PHP and C aren't indexed**, so `breaks` and the after-edit check don't apply to them. Their repositories' few JavaScript or Python files are all that's checked.
5. **effects:**
   - A trailing shell comment is read as arguments: `uv tool install ruff@latest  # Install Ruff globally.` records five installs (`#`, `Install`, `Ruff`, `globally.`, `ruff@latest`).
   - `gh pr merge --squash X` is recorded as "merged pull request --squash".
   - Not recognized:
     - system package installs (`apt-get install`, `apt install`, `dnf install`: 30 of the 37 "looks lasting" commands left unflagged);
     - `npm publish`;
     - `gh release upload`;
     - `go install` of a local or unversioned package (`go install ./cmd/promtool/.`).

     The other unflagged ones are right not to be: `git push --delete` is an undo, `npm publish --dry-run` publishes nothing, and one is an `echo`.
   - Without the output, `git push` and `gh pr create` aren't recorded (by design: the number and the branch come from the output).
6. **ready:**
   - Check names aren't quoted, which can read as nonsense: "isn't ready: CI failed on `731740b`: all required checks passed" (ruff #32101). That's right, since ruff has a required check named "all required checks passed" and it failed. Putting each name in backticks would make that plain.
   - On repositories with no required checks (vue-core), any failing check makes a pull request "not ready", where GitHub says `UNSTABLE` (mergeable). That is the documented default; a `ready:` block in `.gittem/project.yaml` changes it.
7. **failures:** `introduced` from CI alone doesn't check that CI ran the test. A test id no CI job ever ran was labelled "CI passed on the base commit". A test that only a local setup runs (another database, another OS) would get the same label.
8. **latency:**
   - The session start takes 0.3–1.1 s on every repository, whatever its size.
   - The stop after edited, untested files takes about 1 s the first time a session asks (1.6–1.7 s on vscode and kubernetes), and about 190 ms after that.
   - Stops with nothing to say take under 10 ms.

## Caveats

- Shallow clones at a pin: no history, so nothing here measures behaviour that depends on history (blame, hotspots, flaky-test history).
- `breaks` uses deliberately made edits (whole definitions removed, one-line uses added), not real pull request pairs. It shows the mechanism works per language; precision on real changes is in the conflict benchmark ([bench/context](../context/README.md)).
- `effects` replays commands from CI and documentation with empty output (or a sample success output for the four commands above). It doesn't run them, so effects read from a command's real output aren't covered.
- `ready` and `failures` read live GitHub state, which changes by the hour; rerun before quoting.
- Everything ran on one laptop, three repositories at a time.
