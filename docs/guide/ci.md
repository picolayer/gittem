# CI: wait without polling, why it failed, flaky tests

After a push, agents tend to poll GitHub, read whole logs and "fix" tests that would have passed on a re-run. gittem waits for CI on the agent's behalf and wakes it with the answer: what failed, the failing tests with the log lines around them, and whether a test is known to be flaky or quarantined. For the team, it shows where the time between push and merge goes, which tests are flaky, and what the pull requests' checks missed.

| | |
|---|---|
| GUI | **Work → Pull requests** (**Ready?**, **Why failed?**), **Watches**, **Jobs** (GitHub Actions runs), **CI wait** |
| CLI | [`gm wait`](../reference/cli.md#gm-wait), [`gm ci`](../reference/cli.md#gm-ci) and its [`report`](../reference/cli.md#gm-ci-report), [`times`](../reference/cli.md#gm-ci-times), [`flaky`](../reference/cli.md#gm-ci-flaky), [`quarantine`, `quarantined`](../reference/cli.md#gm-ci-quarantine), [`escapes`](../reference/cli.md#gm-ci-escapes), [`check`](../reference/cli.md#gm-ci-check), [`verified`](../reference/cli.md#gm-ci-verified) |
| MCP | [`wait_for`](../reference/mcp.md#wait_for), [`watch`](../reference/mcp.md#watch), [`ci_failure`](../reference/mcp.md#ci_failure), `ci` with an `action` ([tools made of commands](../reference/mcp.md#tools-made-of-commands)), [`github`](../reference/mcp.md#github) |
| API | [`/api/watches`, `/api/watch/events`](../reference/api.md#watches-wake-an-agent-when-something-happens-apiwatches), `/api/ready`, [`/api/ci/failure`](../reference/api.md#why-ci-failed-apicifailure), [`/api/ci/report`](../reference/api.md#ci-wait-report-apicireport), [`/api/ci/times`](../reference/api.md#ci-run-times-apicitimes), [`/api/ci/flaky`](../reference/api.md#flaky-in-ci-apiciflaky), [`/api/ci/escapes`](../reference/api.md#escapes-apiciescapes), [`/api/ci/check`](../reference/api.md#gaps-in-ci-apicicheck), `/api/ci/quarantined` |

## What gittem needs from GitHub

The hub reads GitHub for every command on this page, except `gm ci check`, which reads the workflow files, and `gm ci verified` and `gm ci quarantined`, which run in CI jobs and read only git and the files you give them.

- **A GitHub `origin`.** The project's `origin` remote must be on GitHub, and CI must be GitHub Actions.
- **Credentials on the hub's machine.** `GITHUB_TOKEN` or `GH_TOKEN` in the hub's environment, else the `gh` CLI's sign-in (`gh auth login`); or a [GitHub App](#give-the-hub-a-github-app). Those two variables are only used for github.com. For GitHub Enterprise, sign in with `gh auth login --hostname <host>`, or set `GH_HOST` to the host and `GH_ENTERPRISE_TOKEN` to its token. The token needs to read the repository's pull requests, Actions runs and their logs. [`GET /api/forge`](../reference/api.md#github-apiforge) says which source it used (`env` or `gh`), never the token. Project boards also need the `read:project` scope; nothing on this page does.
- **Publishing a verified result** (`gm verify --record --publish`) posts a commit status with the same token, on github.com, and pushes a ref to `origin` with git's own credentials.

The hub polls GitHub every 30 seconds for projects that have a watch, so an event can arrive up to about 30 seconds after it happens. The hub keeps why a run failed, and the CI flaky list, for an hour, and `gm ci report` for 10 minutes. The logs it reads are kept under `~/.gittem/ci-logs/`, the newest 50.

## GitHub's request limits

GitHub lets an account make 5,000 REST requests an hour, and as many points of GraphQL. The hub reads as you, so its requests count together with those of `gh` and your other tools. To leave you most of it, gittem:

- asks GitHub whether an answer changed before reading it again. "Not changed" doesn't count against the hourly limit;
- keeps what can't change, such as a finished job's log, under `~/.gittem/cache/github/` (256 MB at most) and doesn't ask for it twice;
- stops its reports (`gm ci report`, `flaky`, `times`, `escapes`) when a fifth of the hour's limit is left, and says when it starts over;
- spreads its requests over the minute, to stay under GitHub's per-minute limit too;
- waits for as long as GitHub says when it refuses. Pages keep showing what was read before, and the hub's log says so once.

**Settings → GitHub requests** shows what is left and what it was spent on, as do [`gm github`](../reference/cli.md#gm-github) and the `github` MCP tool with `kind: "limits"`.

### Give the hub a GitHub App

A GitHub App has a limit of its own, apart from yours: 5,000 requests an hour, up to 12,500 on an organization with many repositories and people, or 15,000 on GitHub Enterprise Cloud. Connect one for each organization the hub reads:

1. Press **Settings → GitHub requests → Connect a GitHub App**, or run `gm github connect` in the repository and open the link it prints.
2. GitHub shows the app, filled in. Confirm it. You need to be allowed to make apps for the organization.
3. Pick the repositories it may read.

The app is yours, not gittem's: gittem makes it from a template, and its key stays on the hub's machine, in `~/.gittem/github-apps/`, readable only by you. It can only read: Actions, checks, commit statuses, contents, issues, pull requests, and an organization's project boards.

Where the app is installed, the hub reads as the app. When the app's limit is used up, the hub waits; it doesn't go on with yours. It reads as you only what the app can't see, and [verified results](#skip-jobs-a-trusted-hub-verified) are still posted as you.

**More than one app for an organization** (`--extra`): the hub uses the next when one's limit is used up. Try to do without: GitHub's terms say you may not share tokens to exceed its limits, and that it may suspend access for excessive use.

`gm github disconnect ID` deletes the key here. The app stays on GitHub until you delete it there.

## Wait for CI without polling

Pick one of three ways, depending on what the agent can do while it waits.

### `gm wait`: a command that exits

Run it as a background command. It stores a watch on the hub and exits when the event comes, so an agent that supports background commands is resumed then:

````text
$ gm wait --pr 123 --until merged,ci
gm: waiting for merged, ci_failed, ci_passed on #123 in library (watch w-3f9a1c2e)
CI failed on fix/refund-timeout
Add a timeout to refunds · c3abdda1
https://github.com/acme/shop/actions/runs/…
Job `test (3.12)` failed at step `Run tests` (https://github.com/acme/shop/actions/runs/…/job/…)
Failing test: `tests/test_refunds.py::test_partial_refund`
```
…
E       assert 40.0 == 45.0
…
```
The whole log: ~/.gittem/ci-logs/acme-shop-412377.log (903 lines; the failed step is 211 of them)
````

`--until` takes the event names (`merged`, `closed`, `ci_failed`, `ci_passed`, `approved`, `changes_requested`, `conflict`, `base_moved`, `any`) and the shorthands `ci` (both CI events), `review` (both review events) and `ready`. The default is `merged,closed,ci,review,conflict`. Without `--pr` it waits on the branch checked out here.

| Exit code | Meaning |
|---|---|
| `0` | the event happened |
| `2` | it was a failure: CI failed, changes requested, a conflict, not ready |
| `124` | `--timeout` passed (default 3600 seconds; `0` waits until it happens) |
| `1` | the watch expired or was removed |
| `130` | interrupted (Ctrl-C, or the background command cancelled) |

What already happened answers at once: a pull request that already merged, or CI that already finished on the commit checked out here. The watch lives on the hub, so the wait survives a hub restart, and what happened meanwhile fires once the hub is back. `--json` prints the event as JSON.

### Ready to merge

`--until ready` waits until the pull request is ready to merge as the repository defines it: CI passed on its last commit, the approval branch protection requires, the reviews the team waits for, and every review thread answered. It returns earlier, with `2`, when something needs the author first, and lists it:

```text
$ gm wait --pr 18 --until ready
#18 isn't ready: 1 review thread to answer or resolve
  - `src/api/retry.py:40` (claude): Use the retry helper here. https://github.com/acme/app/pull/18#discussion_r1
- CI passed on `8ee4b86` (4 required checks)
- claude[bot] reviewed at 21:48 UTC
- not waited for: checks branch protection doesn't require: CodeQL failed
Ready means CI passed on the last commit, the approval GitHub requires, claude[bot]'s review and every review thread answered: `[ready]` in `gittem.toml` on `origin/develop`.
```

The definition is the `[ready]` section of `gittem.toml`, read from the base branch on the remote so a branch can't loosen it for itself ([ready to merge](../reference/cli.md#ready-to-merge)). **Ready?** on the **Pull requests** page gives the same answer.

### `wait_for`: block in the tool call

An agent without background commands calls `wait_for`. It blocks for up to 590 seconds (default 540) and returns the event. A `ci_failed` event carries `failure`, the same text as `gm ci`:

```json
// wait_for {"pr":123,"events":["ci_failed","ci_passed"]}
{"event":{"seq":42,"kind":"ci_failed","title":"CI failed on fix/refund-timeout","detail":"Add a timeout to refunds · c3abdda1",
          "pr":123,"branch":"fix/refund-timeout","url":"https://github.com/…/actions/runs/…",…,
          "failure":"Job `test (3.12)` failed at step `Run tests` (…)\nFailing test: `tests/test_refunds.py::test_partial_refund`\n…"}}

// on timeout
{"timed_out":true,"watch":"w-3f9a1c2e","since":42,"hint":"call wait_for again with this watch and since to keep waiting; left alone, the watch expires in 10 minutes"}
```

Call it again with `watch` and `since` to keep waiting without missing anything in between. `events: ["ready"]` waits for [ready to merge](#ready-to-merge), and returns `not_ready` first with what needs the author.

### `watch`: wake a parked agent

A watch with a `wake` command needs nothing to stay running. When it fires, the hub runs the command as a [job](in-flight.md#jobs), with the event in environment variables (`GITTEM_EVENT_KIND`, `GITTEM_PR`, `GITTEM_EVENT_SEQ`, and the whole event as base64 JSON in `GITTEM_EVENT_B64`), never pasted into the command:

```json
// watch
{"pr":123,"events":["ci_failed","changes_requested"],
 "wake":"claude -p \"PR #$GITTEM_PR: $GITTEM_EVENT_KIND. Read the failure and fix it.\" --resume <session>"}
```

**Park** fills in the wake command for a Claude Code agent: `watch {"resume": true}` from its worktree. The hub knows from gittem's hooks which session works there, and resumes it in that worktree, headless (`claude -p`), with a prompt that names the event and the pull request and asks it to find out what happened, fix it, verify, push and park again. The events default to `ci_failed`, `changes_requested` and `conflict`. The agent can then stop waiting and start its next task in another worktree. The machine that runs the wake job needs `claude` on its `PATH`, and the resumed session runs with its usual permission settings, so anything they don't allow is refused rather than asked. Parking is refused before the hooks have seen a session in that worktree, and for other agents; give them a `wake` command.

Watches expire after `hours` (default 24, at most 168), or after the first event with `once`. Wake jobs don't trigger watches, so a failing wake job can't start a loop. `watch {"list": true}` lists watches and the recent events, and `remove` deletes one. More on events and targets: [Watches](in-flight.md#watches).

## Why it failed: `gm ci` and `ci_failure`

`gm ci` reads the newest failing run on the branch checked out here (`--pr N` for a pull request's branch, `--run ID` for one run). For each failed job, three at most, it gives the step that failed, the failing tests with their assertions and the lines around them (from pytest, `go test`, `cargo test`, jest and vitest output), or the errors that stopped the job when no test failed, and where the whole log is kept to grep. Jobs that failed the same way are named once, and a job that only checks that the others passed is one line. An agent calls `ci_failure` with the same arguments:

````text
// ci_failure {"pr":4812}
Job `Build&Test: node-22, ubuntu-latest` failed at step `Test unit` (https://github.com/…/actions/runs/…/job/…)
Failing test: `packages/vite/src/node/__tests__/build.spec.ts:2431 > watch mode runs closeBundle when an output hook fails`
```
$ pnpm run test-unit
FAILED packages/vite/src/node/__tests__/build.spec.ts:2431 > watch mode runs closeBundle when an output hook fails
AssertionError: expected 3 to be 2 // Object.is equality
 ❯ packages/vite/src/node/__tests__/build.spec.ts:2440:22
    2440|       expect(builds).toBe(count)
Process completed with exit code 1.
```
The whole log: ~/.gittem/ci-logs/vitejs-vite-155122502526.log (686 lines; the failed step is 328 of them)
````

Measured in December 2026 on 25 recent failed runs of 11 public repositories, an answer was a median of 19 lines, where the jobs' logs were a median of 858 ([how it was measured](../reference/mcp.md#ci_failure)). When the newest run of each workflow on the branch passed or was cancelled, it says CI isn't failing there.

The answer adds a line when a failing test isn't the change's to fix:

- **Known flaky in CI:** it failed and then passed on a re-run of the same commit in the last 30 days, with how often. Re-run the job before changing code.
- **Quarantined:** it's under `[[quarantine]]` in `gittem.toml` on the default branch, with its owner. It still runs but doesn't block.
- **Failing on the base:** the default branch's newest CI run failed it too.

The same text is in a `ci_failed` event's `failure`, and behind **Why failed?** on **Pull requests**. To ask the same about local test runs, use [`gm failures`](tests.md#is-this-failure-mine-gm-failures).

## Flaky tests in CI: `gm ci flaky`

A run that failed and then passed on a re-run of the same commit was flaky, not fixed. `gm ci flaky` reads the failed attempts of such runs in the last `--days` (default 30), finds the failing tests in their logs, and lists each test with how many runs it failed, the jobs and the last failed attempt:

```text
$ gm ci flaky
acme/shop: 9 runs since 2026-11-20 failed and then passed on a re-run of the same commit. In 7 of them the failed attempt's logs name the failing tests.

Flaky tests:
  3× tests/test_payments.py::test_refund_timeout (in test (3.12), test (3.13); last 2026-12-17: https://github.com/acme/shop/actions/runs/…)
  2× web/src/cart.test.ts > cart > applies coupon (in web; last 2026-12-09: https://github.com/acme/shop/actions/runs/…)

Jobs that failed then passed with no test named:
  2× e2e
```

`gm ci`, `ci_failure`, `ci_failed` events, [`gm failures`](tests.md#is-this-failure-mine-gm-failures) and the context hooks use this list. An agent reads it with `ci {"action": "flaky", "flags": ["--days", "14"]}`.

## Quarantine: flaky tests that don't block

A quarantined test still runs, but its failure doesn't block a merge. The list is `[[quarantine]]` in `gittem.toml`, and each entry needs an owner:

```toml
# gittem.toml
# as the runner prints it
[[quarantine]]
test = "tests/test_payments.py::test_refund_timeout"
owner = "@payments" # required
issue = "https://github.com/acme/shop/issues/88"
since = "2026-12-18"
why = "failed, then passed on a re-run of the same commit 3 times since 2026-11-20"
```

The list counts only as it is on the default branch (in CI, on the base commit), so a change can't quarantine its own failing test. `gm ci quarantine` proposes entries for tests on the CI flaky list that failed and passed on a re-run at least `--min` times (default 2), with owners from CODEOWNERS, else whoever changed the test's file most (`?` when neither is known). `--write` adds them to the working copy's file. It never opens issues: add one for each and review the owners.

In a CI job, let only quarantined failures through. Keep the test step's output, and when the step fails, ask `gm ci quarantined`:

```yaml
- id: tests
  run: pytest 2>&1 | tee test.log; exit ${PIPESTATUS[0]}
  continue-on-error: true
- if: steps.tests.outcome == 'failure'
  run: gm ci quarantined --log test.log
```

It exits `0` when every failing test the log names is quarantined, and `1` otherwise, or when the log names no failing test, since that failure can't be told apart from a real one. It also exits `1` when something other than a test failed, such as a package that didn't build or a test file that couldn't be loaded:

```text
only quarantined tests failed (1 from 4445cafb03f4):
Quarantined: `tests/test_payments.py::test_refund_timeout` (owner @payments, https://github.com/acme/shop/issues/88). It still runs but doesn't block: re-run the job, don't change code for it.
```

[`gm verify`](checks.md#gm-verify-what-ci-would-run-run-here) counts a test step whose only failures are quarantined as passed, marked `!`, with each test's owner.

## Where the time goes: `gm ci report` and `gm ci times`

`gm ci report` covers the pull requests merged in the last `--days` (default 30, at most 90): how long they waited on CI, how many runs each took, which failed, which passed only on a re-run, which merged while checks ran or had failed, how often the base moved under them, by author (marking bots and the agent that wrote a pull request) and by workflow, and what the slowest runs waited on:

```text
$ gm ci report
acme/shop: 42 pull requests merged since 2026-11-20
Waiting on CI per PR: median 18 min, 90th percentile 52 min, 14.6 h in all
Runs per PR: median 3
17 of 42 PRs had a failed run before merging
Failed, then passed on a re-run of the same commit: 6 runs (flaky, not fixed)
Merged while checks were still running: 2; while a check had failed: 1
The base moved during the wait: median 4 pushes per PR; 11 PRs took it in (a merge of the base or a rebase), starting 23 more runs
…
```

`gm ci times --run ID` splits one run's jobs into time queued, in setup (checkouts, toolchains, installs, caches), running tests, and the rest, and marks the jobs the run waited on. Without `--run`, it reads the slowest successful pull request runs of the last 14 days. It compares the shards of one job (`test (2/4)`): when the slowest took a minute or more longer than an even split by test time would, it says how much sooner the run would finish, and it names a shard whose setup took far longer than the others', since a split doesn't fix a cache miss. The **CI wait** page shows both.

## Gaps before they let something through: `gm ci check`

Path filters make CI faster, and they fail silently: a new top-level folder that no filter names merges with no tests, behind a green check. `gm ci check` asks the workflow files what they do with every source file, and finds the folders no job checks, the filters that match nothing, untrusted text that runs as code, jobs that never run, and gates that pass although a job failed. It needs no hub and no token, so it can be a CI step of its own:

```yaml
- run: gm ci check
```

[The reference](../reference/cli.md#gm-ci-check) lists the rules and how to accept a finding with a reason. An agent asks with the `ci` tool, `action: check`, after it adds a folder or edits a workflow.

## What the PRs' checks missed: `gm ci escapes`

An escape is a failure CI found on the default branch that the merged pull request's own checks didn't. For each workflow that went from green to red on a push in the last `--days` (default 14), `gm ci escapes` finds the pull requests merged in between, reads the failing tests, and says why their checks missed it:

| Reason | What happened |
|---|---|
| the workflow didn't run on the PR | its triggers or path filters left it out |
| it ran on an older commit of the PR | the last commit wasn't checked |
| the failing job didn't run on the PR | a job that runs only on pushes |
| merged with it failing or running | nobody waited |
| passed on the PR, but the base moved before the merge | the merged code never ran before it landed |
| passed on the PR's own commit | flaky, or something outside the change |

A test that broke the default branch more than once in the period is marked, and so is one on the flaky list. When a gittem verified result exists for the pull request's head, it's named with what it ran.

## Skip jobs a trusted hub verified

A pull request whose commit a trusted hub verified with [`gm verify --record --publish`](checks.md#verified-results---record-and-gm-verified) can skip the CI jobs that result covers, through [`gm ci verified`](checks.md#skip-a-ci-job-a-trusted-hub-verified-gm-ci-verified) in each job. `gittem.toml` on the base branch says where that's allowed:

```toml
# gittem.toml
[ci]
verified_skips = ["main"] # PRs into these branches may skip verified jobs (globs; unset: any)
full_suite = ["release/*"] # PRs into these never skip
```

Like the trusted keys, it's read from the base commit, so a change can't loosen it for itself. Pushes never skip, so the full suite runs on every push to the default branch, and `gm ci escapes` shows what it caught. A file that doesn't parse, such as one with a misspelled key, skips nothing.

## In the GUI

- **Work → Pull requests** (`/pulls`): open pull requests with their checks state. **Ready?** says what's left before merging, **Why failed?** shows the failed jobs and failing tests, a failed checks icon opens the branch's runs on **Jobs**, and the watch button watches the pull request.
- **Watches** (`/watches`): **New watch**; the active watches, each with its target, events, wake command and how often it fired, and a button to stop it; and the recent events.
- **Jobs** (`/jobs?source=ci`): the project's GitHub Actions runs. Wake jobs started by a watch are tagged "wake" and the event.
- **CI wait** (`/ci-wait`): the `gm ci report` for 7 to 90 days, where the slowest runs' time went with uneven shards, gaps in the workflow files, escapes on the default branch, and the flaky tests with what's quarantined.

## Limits

- GitHub Actions only, with a GitHub `origin`.
- Events come from polling, up to about 30 seconds late.
- `ci_failure` reads three failed jobs per run. A log GitHub no longer keeps can't be read, and the answer says so.
- The CI flaky list only counts re-runs of the same commit. A test that fails on one commit and passes on the next isn't on it.
- Park resumes Claude Code sessions only, on a machine with `claude` on its `PATH`.

A worked example, from a red pull request to a fix: [CI failed: is it your change?](../walkthroughs/red-ci.md). Every `.gittem/` file is in the [configuration reference](../reference/config.md).
