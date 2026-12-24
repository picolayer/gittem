# Tests: run what a change affects

A full test suite is slow, and most of it can't see a given change. gittem traces the change through the code index to the tests that use what changed, and runs those. It also says whether a failing test is the change's at all, which changed lines no test runs, and when the branch has fallen far enough behind its base to rebase. An agent gets the same answers, so it runs a few tests instead of the suite and leaves alone failures that aren't its own.

| | |
|---|---|
| GUI | **Work → Worktrees**: an open row's failing tests with their labels, and on the main checkout what the change reaches; **Jobs**: **Affected tests only**; **Health → Coverage** |
| CLI | [`gm test --affected`](../reference/cli.md#gm-test), [`gm failures`](../reference/cli.md#gm-failures), [`gm coverage`](../reference/cli.md#gm-coverage), [`gm base`](../reference/cli.md#gm-base) |
| MCP | [`detect_changes`](../reference/mcp.md#detect_changes), [`run_job`](../reference/mcp.md#run_job) with `affected`, [`coverage`](../reference/mcp.md#coverage), `failures` and `base` ([tools made of commands](../reference/mcp.md#tools-made-of-commands)) |
| API | [`GET /api/code/changes`](../reference/api.md#change-impact-apicodechanges), `POST /api/jobs` with `affected` ([routes](../reference/api.md#routes)), [`GET /api/failures`, `GET /api/coverage/patch`](../reference/api.md#toolchain-diagnostics-and-coverage), [`GET /api/base-impact`](../reference/api.md#the-base-moved-apibase-impact) |

## Day to day

```sh
gm test --affected --plan                          # what would run, and why
gm test --affected                                 # run it
gm test --affected --cmd "uv run pytest -q {tests}"
gm failures                                        # is a failing test this change's?
gm coverage --affected                             # changed lines no test runs
gm base                                            # far enough behind to rebase now?
```

"The change" is the working tree (committed, staged, unstaged and untracked files) against [the base branch](../reference/cli.md#the-base-branch), the long-lived branch it started from. `--base REV` picks another base, and `--rev REV` selects for one commit (against its parent) or a range `A..B` instead of the working tree.

## See the plan first

`--plan` prints what would run and why, and runs nothing. A change to `scrollJank`, a helper in gittem's Playwright performance suite:

```text
$ gm test --affected --plan
gm test: 3 of 4 test files, about 18 tests (90% of the suite's) against `origin/main` (the default branch of `origin`) (index 66 ms, analysis 123 ms)
gm test: runs `pnpm exec playwright test tests/desktop.perf.ts tests/gui.perf.ts tests/site.perf.ts`: 3 test files; the most relevant: perf/tests/site.perf.ts: perf/tests/lib.ts:scrollJank → perf/tests/site.perf.ts
pnpm exec playwright test tests/desktop.perf.ts tests/gui.perf.ts tests/site.perf.ts
```

Each test comes with its reason chain: the changed symbol, the code that uses it, the test. `lib.ts` and `flows.ts` aren't tests themselves, so the change travels through them to the tests that call them. The plan estimates the size against the whole suite, and how long it takes once gittem has seen runs here print their time (pytest, cargo test, vitest and jest summaries), and names the most relevant tests (5 by default), with a command that runs only those, so you can run them now and leave the rest to CI. `--json` adds every test's reason chain.

Without the plan, `gm test --affected` runs the command and exits with the tests' own exit code, or `0` when nothing is affected. When a runner is given files and finds no test in them, as when its config leaves them out, gittem says which files didn't run. `--cmd` gives the command, with `{tests}` replaced by the selected paths.

## How a change reaches its tests

1. **Changed symbols.** Each changed line belongs to the innermost function, method or class around it. A one-line change in a method is that method's, not its file's. Comments, docstrings and blank lines change no code. A changed line of module-level code, which runs on import, makes the whole file count. A changed import counts for the functions that use the names it brings in, and in a barrel or an `__init__.py` for the files that take those names from there.
2. **Users.** A file that uses a changed name is impacted. A name defined in more than three places only counts in files that already depend on the changed file, so a common method name doesn't pull in the whole repository. Names that are everywhere (`run`, `get`, `new`) and names under three letters aren't followed alone: a method counts in files that also name its class, a function in files that import it or its module. A default export is followed under the name each importer gives it. A deleted module counts in the files that still import it.
3. **Mentions.** Test files that name a changed file by path, or are named after it (`test_pricing.py` for `pricing.py`), count. So do test files that mention a distinctive string from the changed lines, such as an option or a key, when at most 12 test files do. A changed data file (JSON, YAML, SQL, a template, a snapshot) counts as a change to the code that names it, by path or by a distinctive file name, in tests and in the code they test.
4. **Contracts between services.** A GraphQL resolver or HTTP route the change touched links to the code that calls it in other files and languages, such as the web app's query for an API's field. Only the code that names that operation or route carries the change on.
5. **Further out.** In an impacted file, only the functions that contain a use carry the change on, by their own names, file by file. gittem follows it through 2 files, and on through up to 5 while it reaches no more than 40 test files or a sixth of the suite. When there are more tests further out, the answer says how many, and `--depth` (1 to 6) selects them. A method is followed to the files that name its class, a class that inherits it, or a function that returns it, as in `Test.createTestingModule(…).compile()`. A method that a base class or a framework calls carries the change on by its class. Test helpers, builders and fake servers carry it on to the tests that use them. In a `conftest.py`, a fixture carries it to the tests that use the fixture; a hook or an autouse fixture, to its whole folder.
6. **Tests.** What a runner collects among the files reached: pytest's `python_files`, `*.test.*` and `*.spec.*` for JavaScript, a Playwright suite's `testMatch`, `*_test.go`, C# test classes.

A framework can call the changed code for a test that never names it. So the answer also counts the other test files that load a changed file, through any chain of imports (Python, JavaScript and TypeScript): "72 more test file(s) load the changed code, and none was seen to use what changed". For a framework's core, run the full suite before you rely on the result.

How it falls back when a trace can't say more:

| What changed | What runs |
|---|---|
| A dependency or root test config: lockfiles, `pyproject.toml`, `package.json`, `Cargo.toml`, `go.mod`, pytest and tox config | the full suite; the plan says why (`full_suite`) |
| Code that reaches every test file of the suite | the full suite, with the runner's own defaults |
| Code in a Cargo crate, with no test file selected | that crate's own tests, such as `cargo test -p gm` |
| Go code | `go test` on the changed packages, those whose code uses the change and those that import a changed package: `go test ./doc ./cmd` (more than 60: the whole module) |
| A JavaScript package whose `test` script isn't one vitest or jest command | the whole package's script, unless `commands` under `[test]` gives its command |
| Code in a language gittem doesn't trace to tests (Swift, Java, …) | nothing; listed under `uncovered`, to run its suite yourself |
| A data file that no code names, or a symbol called `run` whose users can't be told from others' | nothing; the answer names it as not followed (`unfollowed`), so you can run the tests that cover it |
| Vendored or generated files | nothing; listed under `vendored` |

gittem's own Rust tests live inside its modules, so a change to a Rust function runs the crate's tests:

```text
$ gm test --affected --plan
gm test: no test files selected; 1 affected package(s) run their own tests against `origin/main` (the default branch of `origin`) (index 61 ms, analysis 192 ms)
gm test: runs `cargo test -p gm`: 1 of its files changed, 27 use the change
cargo test -p gm
```

The full rules are in the [change impact reference](../reference/api.md#change-impact-apicodechanges).

### Commands per package

gittem picks the command: pytest for Python, `cargo test -p` for a crate, `go test` on the Go packages the change reaches, `dotnet test` filtered to the selected classes, a JavaScript package's test script with its selected files when that script is one vitest or jest command. When it can't run the selected files, set the package's command, by folder, in [`gittem.toml`](../reference/cli.md#project-settings). `{tests}` becomes its selected files, relative to that folder. The plan above came from the `perf` line; without it, the plan ran the `perf` package's whole test script and said to set one:

```toml
# gittem.toml
[test]
python_files = ["test_*.py", "check_*.py"] # what pytest collects, when its own config doesn't say
infrastructure = ["tests/support/**"] # test code that is never a test itself
vendored = ["ios/ThirdParty/**"] # not your code: a change there needs no suite
shortlist = 5 # how many of the most relevant tests the plan names

[test.commands]
perf = "pnpm exec playwright test {tests}"
"." = "uv run pytest -q {tests}" # `.` is the root
```

## For agents: `detect_changes`

`detect_changes` gives an agent the same analysis without running anything: counts first, then the changed symbols, the files that use them, the shortlist, the commands and the tests with their reasons. It stays under about 8 KB, says what it left out, and pages the tests with `offset` and `limit` (`detail: true` for up to 40 KB). With `rev` it analyzes one commit, read from git even when it isn't checked out:

```json
// detect_changes {"rev": "c99a574"}
{"summary":"2 changed file(s), 2 changed symbol(s); 17 file(s) use them (11 directly); 3 of 4 test files selected (about 18 tests, 90% of the suite's); 1 command(s)",
 "graph":"c99a574c78's own tree, read from git (the checkout is another commit or has changes)",
 "changed":[{"path":"perf/tests/lib.ts","status":"modified","symbols":["scrollJank"]},
            {"path":"web/src/lib/format.ts","status":"modified","symbols":["duration"]}],
 "impacted_by_depth":{"1":11,"2":6},
 "directly_impacted":["web/src/components/app/ci.tsx (uses duration)","web/src/pages/jobs.tsx (uses duration)",…],
 "infrastructure":["perf/tests/flows.ts","perf/tests/lib.ts"],
 "shortlist":{"tests":[{"ids":null,"path":"perf/tests/site.perf.ts","why":"perf/tests/lib.ts:scrollJank → perf/tests/site.perf.ts"},…],"commands":[],"more":0},
 "commands":[{"command":"npm --prefix perf test","why":"the whole package: its test script isn't one vitest or jest command (set `commands` under `[test]` for `perf` in `gittem.toml` to run only the selected files); …"}],
 "tests":[{"path":"perf/tests/gui.perf.ts","why":"perf/tests/lib.ts:scrollJank → perf/tests/flows.ts:idleLiveUpdates → perf/tests/gui.perf.ts"},…],
 "tests_selected":3,"tests_total":4,
 "omitted":"Left out to stay within 8 KB: 2 more directly impacted files. Pass detail: true for more, or offset and limit to page the tests."}
```

This answer came from the hub's checkout, which had no `commands` under `[test]` yet, so `commands` runs the `perf` package whole. `directly_impacted` is the blast radius. Here `duration` is used by nine files of the web GUI, and no test reaches any of them: the selected tests cover only the `scrollJank` half of the change. That is worth knowing before saying a change is safe.

## What a change ships in: `gm deploy --affected`

Beside the tests, `gm deploy --affected` lists the services, web apps, functions and jobs the change ships in: those it edits, those whose code uses what it edits, and those whose build includes a local package it edits (a .NET project reference, a workspace package, a Cargo path dependency). It deploys nothing; use it to know what to redeploy, or what to watch after the merge.

```
$ gm deploy --affected
1 changed file(s) vs `origin/master`.
The change ships in 3 deployables:
- Emby.Server.Implementations.Fuzz (tool) at `fuzz/Emby.Server.Implementations.Fuzz`: its build includes changed packages: MediaBrowser.Common/Extensions/BaseExtensions.cs (in MediaBrowser.Common)
- Jellyfin.Api.Fuzz (service) at `fuzz/Jellyfin.Api.Fuzz`: its build includes changed packages: MediaBrowser.Common/Extensions/BaseExtensions.cs (in MediaBrowser.Common)
- Jellyfin.Server (service) at `Jellyfin.Server`: its build includes changed packages: MediaBrowser.Common/Extensions/BaseExtensions.cs (in MediaBrowser.Common)
```

That was one method changed in a shared library of jellyfin. No call reaches the servers by name within two hops, but each one builds the library in. Agents get the same with `detect_changes` and `deploys: true`. Reference: [`gm deploy`](../reference/cli.md#gm-deploy).

### On another machine: `run_job` with `affected`

`run_job {"affected": true, "command": "uv run pytest -q {tests}"}` selects the tests the same way and runs them as a job on the best machine: an always-on box or a cloud node before a laptop. It waits up to 10 minutes and returns the job with the last 200 lines of output. Without `command`, the suggested commands run in turn. When nothing is affected, no job runs and the answer is `{"skipped": true, "reason": …, "selection": …}`. In the GUI, tick **Affected tests only** on **Jobs**. The job then says what it selected, such as "Affected tests · 3 of 4 test files. Traced from 2 changed files vs origin/main in 123 ms.", or "full suite." with the reason, and names changed files in languages gittem doesn't select tests for yet (Java, Kotlin, Ruby, PHP, C and others).

## Flaky tests seen here

gittem keeps which tests failed and which passed in each run: runs of `gm test` and `gm verify`, and the test commands agents run themselves, read by the [context hooks](agents.md#context-without-asking). It reads pytest, `go test` (plain or `-json`) and `cargo test` output. A test is flaky when it failed and passed on the same code: the same commit, with the same content in every changed or untracked file.

```sh
gm test --flaky      # the tests known to be flaky here; --json for JSON
```

An agent is told before a test run which tests in it are flaky, after the run when a flaky test failed, and before it edits a flaky test. Flaky tests in CI are a separate list, read from GitHub: see [flaky tests in CI](ci.md#flaky-tests-in-ci-gm-ci-flaky).

## Is this failure mine? `gm failures`

Before debugging a failing test, `gm failures` says whose it is. Each failing test of the newest run on this code gets one label, from the first evidence that holds:

| Label | When |
|---|---|
| this machine | its output says this machine lacks something the run needs: a service it connects to, Docker, a free port, a program, Playwright's browsers, an environment variable, an installed package, or a GNU tool where this machine has BSD's |
| flaky | it failed and passed on the same code here or in CI, or it's quarantined in `gittem.toml` |
| fails on the base too | it failed on an unchanged checkout of the base commit here, or the base branch's newest CI run failed it. Never for a test the base doesn't have |
| this change's | it passed on the base commit here; or, from CI alone, every run on the base commit passed |
| not checked on the base yet | nothing says yet |

`--baseline` settles the unknown ones: it runs them on the base commit, in a snapshot outside your checkout with its installed dependencies linked in, and keeps the run so later sessions have the labels.

```text
$ gm failures --baseline
gm failures: running 2 tests on the base commit `16177ce` of `origin/main`, in a snapshot outside this checkout
Failing tests, against `origin/main` (from the base commit `16177ce`; `main` is the default branch: its copy on the remote):
- `tests/test_calc.py::test_add`: this change's: it passed on the base commit `16177ce` here just now
- `tests/test_calc.py::test_broken`: fails on the base too: it failed on the base commit `16177ce` here just now
- `tests/test_calc.py::test_db`: this machine: a service it connects to isn't reachable from this machine (a database, a cache or the network): `E ConnectionRefusedError: [Errno 61] Connection refused`
```

`gm test` prints the labels after a run with failures, and the context hooks give them to an agent after its own test command. The MCP tool is `failures`, with the command's flags: `{"flags": ["--baseline"]}`. `--offline` doesn't read the base branch's CI. The command always exits `0`: it reports.

## Changed lines no test runs: `gm coverage --affected`

`gm coverage --affected` runs the affected tests under the project's coverage tool (see [`gm tools`](checks.md#the-projects-toolchain-gm-tools)) and lists the changed code lines none of them run:

```text
$ gm coverage --affected
pytest-cov in .: ran (8412 ms, exit 0)
9.8% of 24517 lines in 186 files run by these tests

Your change: 10 of 20 changed code lines run by tests (50%)
  not run: src/app/services/orders/refunds.py:62-63,67,70,74,77,80,83,86,89
```

Only code lines count: a changed blank line or comment is never "not run". An agent calls `coverage {}` after adding code; it can take as long as the tests, and says so when it is still running. Every run is kept per commit: `gm coverage --history` and **Health → Coverage** show the trend, and a **Check** for each checkout with changes ([coverage guide](health.md#coverage)).

## How far behind the base: `gm base`

A branch that falls behind its base tests against code that is no longer there. `gm base` says how far behind it is and whether to rebase now:

```text
$ gm base
Branch `fix/check-render` is 40 commits behind `origin/main`. Changed on both sides, so a rebase may conflict: `crates/gm/src/checks/render.rs`. Rebase now, while it's small: `git rebase --autostash origin/main`, then run the affected tests again.
  main: current
```

It advises a rebase when the branch is 30 commits behind or more, misses a commit 3 days old or more, changed a file the base changed too, or the base changed the agents' instruction files. `[branches]` in `gittem.toml` changes the numbers. The hub fetches the important branches every 5 minutes, so the answer is current; `--refresh` fetches first. An agent is told the same at the start of a session and again when it gets worse. When the base moves, a watch on the worktree is told whether what came in reaches the change's tests, and which to run again ([the base moved](in-flight.md#the-base-moved-does-it-matter)). The MCP tool is `base`.

## In the GUI

- **Work → Worktrees**, an open row: **Failing tests**, the last failing run with each failure's label; **The base moved: does it matter?**; on the main checkout, **What the change reaches**: the files it touches and reaches, the tests to run with why each runs, and the deployables it ships in.
- **Jobs**: **Affected tests only** runs the selection on a node, with the selection's size on the job.
- **Health → Coverage**: the trend, the files with the most untested lines, and **Check** for each checkout with changes.

## Limits

- Selection follows names in the code. A test that reaches changed code or data only through a name built at run time (`f"{country}.json"`), or through configuration, isn't selected; CI's full run on the default branch still catches it.
- `detect_changes` answers for the agent's own checkout, a linked worktree included. **What the change reaches** answers for the checkout the hub serves, and `run_job` with `affected` for the node's copy of the project: in a worktree, run `gm test --affected` there, or pass `rev` for a commit.
- Flaky tests are recorded from pytest, `go test` and `cargo test` output. `--baseline` narrows the command to the failing tests for pytest, `go test`, `cargo test`, vitest and jest, and runs other commands whole.
- `gm coverage --affected` runs the affected tests under coverage, so it takes at least as long as they do. Rust coverage needs `cargo-llvm-cov` and LLVM tools that match rustc.

Worked examples: [change code that other code depends on](../walkthroughs/change-shared-code.md), and [CI failed: is it your change?](../walkthroughs/red-ci.md).
