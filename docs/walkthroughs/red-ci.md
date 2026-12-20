# CI failed: is it your change?

A red CI run doesn't always mean your change broke something. The test may be flaky, already failing on `main`, or failing only on one machine. This walkthrough takes one failed run from the moment the agent hears about it to the fix, and shows how to tell those cases apart before anyone changes code. It's for agents that get woken by a failure and for the people who review what they do about it.

## Scenario

An agent fixed `within: 1h 30m` in gittem's `ready:` section on the branch `fix/within-spaces`, pushed it as pull request #57, and parked ([fix a bug](fix-a-bug.md) has the steps up to here). Its first version removed every space before reading the duration, so `1 30m` now reads as `130m`. CI runs gittem's workflow: `cargo test` on Linux and macOS, the web GUI's checks, and `gm check`. Two tests fail on Linux. One is the agent's; the other fails now and then on unchanged code.

## What you need first

- A hub with the repository added and the agent connected over MCP and hooks: [quick start](../guide/getting-started.md), [an agent's workflow](../guide/agents.md#setup).
- `gh` signed in, or `GITHUB_TOKEN` or `GH_TOKEN` set where the hub runs, with access to the repository's pull requests, Actions runs and logs. CI must be GitHub Actions ([what gittem needs from GitHub](../guide/ci.md#what-gittem-needs-from-github)).

Agent calls are written `tool {arguments}`; tools other than the five listed by default go through the `gittem` tool ([which tools an agent sees](../reference/mcp.md#which-tools-an-agent-sees)). A person runs the dedicated `gm` command. The CI run on this page is made up, and so is its flaky test: the outputs follow gittem's formats, and the lines marked as real runs come from gittem's repository.

## Steps

### 1. Hear about it without polling

A parked agent is resumed by the hub in its worktree, with this prompt:

```text
gittem woke you: ci_failed on PR #57. The event is base64 JSON in $GITTEM_EVENT_B64. Find out what happened with the gittem tools (ci_failure for CI, conflicts for a conflict, github for reviews), fix it, verify, push, and park again with watch {resume: true}.
```

An agent that waits instead gets the event from `wait_for {"pr": 57, "events": ["ci_failed", "ci_passed"]}`, with the failure in its `failure` field. A person, or an agent's background command, uses `gm wait`, which exits `2` and prints the event and the failure:

```text
$ gm wait --pr 57 --until ci
gm: waiting for ci_failed, ci_passed on #57 (watch w-…)
CI failed on fix/within-spaces
fix(ready): accept a space between the parts of within · 9f2c41ab
https://github.com/picolayer/gittem/actions/runs/…
Job `gm (ubuntu-latest)` failed at step `Test` (…)
…
```

The hub polls GitHub every 30 seconds for projects with a watch, so the event arrives up to about 30 seconds after the run ends. See [wait for CI without polling](../guide/ci.md#wait-for-ci-without-polling).

### 2. Read why it failed

```text
gittem {"tool": "ci_failure", "args": {"pr": 57}}
```

```sh
gm ci --pr 57
```

````text
Job `gm (ubuntu-latest)` failed at step `Test` (https://github.com/picolayer/gittem/actions/runs/…/job/…)
Failing tests: `ready::tests::reads_the_definition_and_says_what_is_wrong_with_it`, `hub::tests::a_watch_outlives_a_restart`
```
$ cargo test --locked
---- ready::tests::reads_the_definition_and_says_what_is_wrong_with_it stdout ----
thread 'ready::tests::reads_the_definition_and_says_what_is_wrong_with_it' panicked at crates/gm/src/ready/tests.rs:165:5:
assertion `left == right` failed: not inside a number
  left: Some(7800)
 right: None
---- hub::tests::a_watch_outlives_a_restart stdout ----
…
```
The whole log: ~/.gittem/ci-logs/picolayer-gittem-….log (2140 lines; the failed step is 1873 of them)
Job `gm (macos-latest)` failed at step `Test` (https://github.com/picolayer/gittem/actions/runs/…/job/…)
Failing test: `ready::tests::reads_the_definition_and_says_what_is_wrong_with_it`
…

Known flaky in CI: `hub::tests::a_watch_outlives_a_restart` failed and then passed on a re-run of the same commit 3 times since 2026-11-20. Re-run the job before changing code for it.
````

For each failed job (three at most) you get the step, the failing tests with their assertions, and where the whole log is kept, to grep rather than read. Jobs that failed the same way are named once. The lines at the end say which failures aren't the change's to fix.

### 3. Label each failure

`gm failures` gives each failing test one label, from the first evidence that holds. Pass the test ids from CI:

```sh
gm failures 'ready::tests::reads_the_definition_and_says_what_is_wrong_with_it' 'hub::tests::a_watch_outlives_a_restart'
```

```text
Failing tests, against `origin/main` (from the base commit `4445caf`; the default branch of `origin`):
- `ready::tests::reads_the_definition_and_says_what_is_wrong_with_it`: this change's: CI passed on the base commit `4445caf` (`CI` and the rest), if CI runs this test: CI doesn't list the tests it passed, and one only a local setup runs gets this label too. `gm failures --baseline` runs it on the base here to be sure (https://github.com/picolayer/gittem/actions/runs/50678510566)
- `hub::tests::a_watch_outlives_a_restart`: flaky: in CI it failed and then passed on a re-run of the same commit 3 times since 2026-11-20
```

The first test's line is from a real run. The labels:

| Label | When | What to do |
|---|---|---|
| this change's | it passed on the base commit here, or CI passed on the base commit | Fix it |
| fails on the base too | it failed on the base commit here, or the base branch's newest CI run failed it | Leave it; rebase once the base is fixed |
| flaky | it failed and passed on the same code, here or in CI, or it's quarantined | Re-run the job; don't change code for it |
| this machine | its output says this machine lacks something: a service, Docker, a free port, a program, a browser, a variable | Fix the setup, not the code |
| not checked on the base yet | nothing says yet | `gm failures --baseline` runs it on the base commit, in a snapshot outside your checkout |

An agent calls `gittem {"tool": "failures", "args": {"flags": [...]}}` with the same flags. With hooks installed, it gets the labels after its own test command without asking. See [is this failure mine?](../guide/tests.md#is-this-failure-mine-gm-failures).

### 4. Re-run only what failed, here

Run the one test that is the change's, not the suite:

```sh
cargo test -p gm ready::tests::reads_the_definition_and_says_what_is_wrong_with_it
```

It fails the same way here: `seconds("1 30m")` returns `Some(7800)`. The fix skips a space only between parts, not inside a number, as in [fix a bug](fix-a-bug.md#5-make-the-edit). After the fix, the hooks record the passing run, and the agent runs what the change reaches before pushing:

```sh
gm test --affected
gm verify            # CI's steps for this change, run here
```

`gm verify` ends with `gm verify: N steps passed in …` or with the failing steps. Its test steps run the tests the change reaches, and a test step whose only failures are quarantined counts as passed, marked `!` ([gm verify](../guide/checks.md#gm-verify-what-ci-would-run-run-here)).

### 5. Re-run the flaky job instead of fixing it

The flaky test isn't the change's. Re-run the failed jobs on GitHub:

```sh
gh run rerun <run id> --failed
```

To see which tests fail and then pass on a re-run of the same commit, and how often:

```text
$ gm ci flaky
picolayer/gittem: 4 runs since 2026-11-20 failed and then passed on a re-run of the same commit. In 4 of them the failed attempt's logs name the failing tests.

Flaky tests:
  3× hub::tests::a_watch_outlives_a_restart (in gm (ubuntu-latest); last 2026-12-18: https://github.com/picolayer/gittem/actions/runs/…)
  1× …
```

An agent reads the same with `gittem {"tool": "ci", "args": {"action": "flaky"}}`. The list feeds `gm ci`, `ci_failure`, `ci_failed` events, `gm failures` and the hooks, so every agent is told before it edits code for a flaky test ([flaky tests in CI](../guide/ci.md#flaky-tests-in-ci-gm-ci-flaky)).

### 6. Quarantine a test that keeps failing

When a flaky test keeps blocking merges, someone owns it and it stops blocking:

```text
$ gm ci quarantine
# Add to .gittem/quarantine.yaml (owners from CODEOWNERS, else who changed the test most; `?` when unknown):
tests:
  - test: hub::tests::a_watch_outlives_a_restart
    owner: '?'
    since: 2026-12-20
    why: failed, then passed on a re-run of the same commit 3 times since 2026-11-20
```

`--write` adds the proposal to the file. Name an owner, add an issue, and merge it in its own pull request: the list counts only as it is on the default branch, so a change can't quarantine its own failing test. A quarantined test still runs. `gm ci`, `ci_failure` and `gm verify` say so, and `gm ci quarantined --log FILE` in a CI step lets a run through when every failing test is quarantined ([quarantine](../guide/ci.md#quarantine-flaky-tests-that-dont-block)).

### 7. Push and wait again

```sh
git commit -am "fix(ready): skip a space only between the parts of within"
git push
gm wait --pr 57 --until ci
```

Or park again with `gittem {"tool": "watch", "args": {"resume": true}}`. When CI passes, go on to [wait until it's ready to merge](fix-a-bug.md#12-wait-until-its-ready-to-merge).

## In the GUI

- **In flight → Pull requests:** **Why failed?** on the pull request's row shows the same answer as `gm ci`; a failed checks icon opens the branch's runs on **Jobs**.
- **In flight → Worktrees:** an open row shows the worktree's last failing test run, each failure labelled.
- **In flight → Watches:** the watch that woke the agent, and the event.
- **In flight → CI wait:** the flaky tests, how often each failed, and what's quarantined.

## What you used

| Step | Agent | Person | Feature | Reference |
|---|---|---|---|---|
| Hear about it | `watch` with `resume`, `wait_for` | `gm wait` | [CI](../guide/ci.md#wait-for-ci-without-polling) | [watch](../reference/mcp.md#watch), [wait_for](../reference/mcp.md#wait_for), [CLI](../reference/cli.md#gm-wait) |
| Why | `ci_failure` | `gm ci` | [CI](../guide/ci.md#why-it-failed-gm-ci-and-ci_failure) | [MCP](../reference/mcp.md#ci_failure), [CLI](../reference/cli.md#gm-ci) |
| Labels | `failures` | `gm failures` | [Tests](../guide/tests.md#is-this-failure-mine-gm-failures) | [CLI](../reference/cli.md#gm-failures) |
| Re-run here | hooks | `gm test --affected`, `gm verify` | [Tests](../guide/tests.md), [Checks and verify](../guide/checks.md) | [CLI](../reference/cli.md#gm-test), [CLI](../reference/cli.md#gm-verify) |
| Flaky | `ci` with `action: flaky` | `gm ci flaky` | [CI](../guide/ci.md#flaky-tests-in-ci-gm-ci-flaky) | [CLI](../reference/cli.md#gm-ci-flaky) |
| Quarantine | | `gm ci quarantine` | [CI](../guide/ci.md#quarantine-flaky-tests-that-dont-block) | [CLI](../reference/cli.md#gm-ci-quarantine) |

## When things go differently

- **The test fails on `main` too.** `gm ci` and `ci_failure` end with ``Fails on `main` too: `<test>` failed in `CI` at `<sha>` (<date>: <url>). It isn't this change's: rebase once `main` is fixed, or leave it.`` Don't fix it in this pull request; say so in a comment.
- **The base moved and the failure came with it.** CI tests the pull request merged with its base. `conflicts` and `gm base` say how far behind the branch is and whether the base changed your files. Rebase, then run the tests the `base_moved` event names ([the base moved](../guide/in-flight.md#the-base-moved-does-it-matter)).
- **It fails only here.** A failure labelled `this machine` names what's missing, such as `a service it connects to isn't reachable from this machine`. Start the service, or leave the test to CI.
- **No test failed, but the job did.** The answer shows the errors that stopped the job instead, such as a build error, a lint or `gm check`. Run that step here: `gm verify` runs CI's steps for this change.
- **A job only checks that the others passed.** It's one line: ``Job `…` failed because the jobs above did``.
- **The log is gone.** GitHub deletes old logs; the answer says it couldn't read them. Re-run the job to get a new one.
- **CI isn't failing, or hasn't finished.** The answer says so instead (real runs):

  ```text
  $ gm ci --branch main
  CI isn't failing on `main`: the newest run of each workflow passed or was cancelled (Deploy site to GitHub Pages: success, CI: success).
  $ gm ci
  No finished CI run on `fix/within-spaces` among the repository's last 50 runs.
  ```

- **The failure isn't in the first three jobs.** `ci_failure` reads three failed jobs per run. Open the run on **Jobs**, or pass `run` for another run.
