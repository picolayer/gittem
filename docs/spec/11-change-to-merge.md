# gittem spec — From change to merge

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 17. From change to merge

Agents write a change in minutes. Then they wait. A typical loop on a busy repository goes like this:

1. The agent pushes and waits for CI.
2. A test fails, so it pushes a fix and waits again.
3. Meanwhile someone merges, so it rebases and waits a third time.

On busy repositories agents spend more time waiting for CI than working. Every check on the run costs tokens. Teams start asking whether to drop CI on pull requests and have agents "run the tests locally and paste proof into the PR".

Most of the waiting comes from running CI more than once per pull request, not from one slow run. So the fix isn't to drop CI. It's to move most of the work before the push and run only what the change reaches. Then CI can reuse what was already verified. CI stays the gate, but most of the time it has little left to do.

### 17.1 Where the time goes

Before changing anything, a team needs these numbers for its own repository. gittem already mirrors GitHub Actions runs ([in flight](../guide/in-flight.md#jobs)), so it can work them out:

- **Time waiting on CI per PR.** The wall-clock time while at least one run was going, over every commit pushed, not only the last.
- **Runs per PR**, and how many PRs had a failed run before they merged.
- **Re-runs of the same commit.** A pass on a re-run of the same commit is a flaky test, not a fix.
- **Base moves during the wait**, and how many of them forced a rebase and another run.
- **Merged before green**: PRs that landed while required jobs were still running.
- **Critical path of a run**: which job finishes last. That is often one slow shard of a sharded suite, or setup time.

### 17.2 User stories

The roles:

- **Operator:** a person running several agents.
- **Agent:** a coding agent working in a worktree.
- **Reviewer:** reads and approves the change.
- **Platform owner:** owns CI, its speed and its cost.
- **Release owner:** decides what ships.

"Builds on" names what gittem has today. Everything else is new.

| # | Story | Done when | Builds on |
|---|---|---|---|
| L1 | **See the wait.** As an operator, I want to see how long my PRs wait on CI and why, so I know where to cut. | `gm ci report` and a GUI page show the numbers in §17.1 per repo, branch and author (person or agent) for any period. They match what a script over the GitHub API finds. **Built in part, December 2026:** `gm ci report`, the **CI wait** page and `GET /api/ci/report` show all of §17.1, per repo and author, for 7 to 90 days. Base moves were added later in December 2026. Over 14 days, prometheus/prometheus's base moved a median 11 times while a PR waited. 15 of its 64 PRs took the base in, starting 184 more runs. For vite, 9 of 64 PRs took it in, starting 75 more runs. Every flagged PR checked against GitHub's own record agreed: 33 of 33 on prometheus, 10 of 10 on pytest and 21 of 21 on vite. Each had a merge of the base among its commits, or a force-push in its timeline, and none of the PRs not flagged had a merge of the base. Rebases whose message changed aren't counted. A separate script over the GitHub API matched 66 of 67 PRs from three public repositories to the minute and the run count. The other PR had a run that never started a job. | GitHub Actions mirroring |
| L2 | **Green before the first push.** As an agent, I want to run what CI would run for my change before I push: the affected tests, lint and type checks, in my worktree. That way the first CI run passes. | `gm verify` maps each CI job to a local command and runs only the jobs and tests the diff reaches. It gets each worktree its own database and ports. On the benchmark below, it catches at least 80% of the failures CI would have found, in under 10% of a full CI run's runner time. | `gm test --affected`, `gm check`, worktree ports, local services |
| L3 | **Proof CI can trust.** As a reviewer, I want the result of local verification on the exact commit, produced by gittem, not written by the agent. Then nobody has to trust a claim in the PR description. | A `gittem/verified` check run on the commit. It lists the tree, the jobs, the commands, the results, how long they took and which machine ran them, and links to the logs. Agents can start a verification but can't write a result ([§17.3](#173-trusting-results-from-a-laptop)). **Built in part, December 2026:** `gm verify --record`, the MCP tool `verify` on a committed tree and `POST /api/verify` have the hub run the verification and keep a record signed with the hub's ed25519 key. It holds the commit and tree, each step's command, result, time and log, the toolchains and the machine. A worktree with uncommitted changes is refused. `gm verified` checks the signature and names the signer: this hub, a paired teammate's hub, or an unknown key. `--publish` posts a commit status, `gittem/verified`, since a check run needs a GitHub App. Not yet: a GitHub App with check runs that link to the logs, and keeping the key away from processes running as the same user. | MCP, agent rules |
| L4 | **CI skips what's verified.** As a platform owner, I want CI jobs whose exact inputs already passed to finish at once. | A GitHub Action step looks up the job's inputs hash. When a trusted passing result exists for those inputs, the job ends green and links to that result. Otherwise it runs as usual. Turning it off restores today's CI. **Built in part, December 2026:** `gm verify --record --publish` pushes the signed record with the commit (`refs/gittem/verified/<sha>`). In a job, `gm ci verified --job …` sets `verified=true` only when all of these hold. The signer's key is in `.gittem/verified-keys` on the base commit. The tree CI checked out is the verified tree. That job and matrix copy ran with nothing but setup left out, and passed. Later steps skip on the output. The inputs are the whole tree, not a hash per job. In an offline test with a local origin standing in for GitHub, 9 of 9 checks held. Covered jobs were skipped, and a step that needed a secret kept its job running. An edited record, a moved base and a change that adds its own key were all refused. Not yet: a published action that installs gm, inputs hashes per job, spot checks, and a run on GitHub itself. | Shared build cache |
| L5 | **A re-push reruns only what changed.** As an agent pushing a review fix, I want only the jobs and tests whose inputs changed since the last verified tree to run again. | Results are cached by job and inputs hash. A one-line fix reruns the tests that reach that line, locally and in CI. **Built in part, December 2026, locally:** `gm verify --since` and every `--record` build on the branch's newest passing verified result. A test step that passed there runs only the tests the diff since reaches, and is carried over when nothing it tests changed. In a test, a docs-only re-push carried the test step over, and a change to one module ran only that module's test file. Not yet: keying results by each job's inputs hash rather than by commit ancestry, and the CI side (L4). | Affected tests, content-addressed cache |
| L6 | **The base moved: does it matter?** As an agent waiting to merge, I want to know within seconds whether a merge into the base touches what my change depends on. | On `base_moved`, gittem traces the incoming change through the code index. When it is disjoint from what the PR's tests reach, the verification carries over to the rebased tree. When it isn't, only the tests in the overlap rerun, and the agent is told to rebase early, before conflicts pile up. **Built in part, December 2026:** when the default branch moves, each worktree with a change of its own gets a `base_moved` event of its own. It says whether the incoming change reaches the change's tests, which test files to run again, which files both sides changed, or that it can affect every test. It also says whether a verified result still holds. `GET /api/base-impact` and the MCP tool `conflicts` answer on demand. On a prometheus worktree (1,041 Go files), the answer took 0.15 s for a 4-commit move and 0.2 s for a 103-commit move. **Carrying a result over a rebase, built later in December 2026:** `--since auto` finds the result from before a rebase in the branch's reflog, and diffs from that commit itself. A test step whose tests the base's changes don't reach is carried over to the rebased commit. In a test, a rebase onto a docs-only move carried the test step over and ran only the lint step. A rebase onto a move that added a test ran only that test file. A rebase still needs `gm verify --record` again, because CI checks the exact commit. | Watches, conflict prediction, change impact |
| L7 | **Don't wait, get woken.** As an operator, I want an agent that pushed to start its next task instead of watching CI. | The agent parks the PR with a watch and starts the next task in a new worktree. It is woken on `ci_failed`, `changes_requested` or `conflict`. On the benchmark, agents using gittem make no calls just to check CI status. **Built in part, December 2026:** `watch {resume: true}` parks a change. The hub fills in a wake command that resumes the Claude Code session its hooks last saw in that worktree, headless, on `ci_failed`, `changes_requested` or `conflict`. In a test with two worktrees and a stand-in for `claude`, a conflict ran the resume command for the right session, in its own worktree, 17 s after the overlapping edit. Not yet: the benchmark measurement, and resuming agents other than Claude Code. | Watches, worktrees ready in a second |
| L8 | **Failures an agent can read.** As an agent, when a job fails I want the failing tests, their assertions and the log lines around them, not the whole log. | The `ci_failed` event and the MCP tool carry a structured failure parsed from JUnit, pytest, vitest or `go test` output, at most a few hundred lines. The raw log stays one call away. **Built, December 2026,** for GitHub Actions. `ci_failed` events carry `failure`, and there are the MCP tool `ci_failure`, `gm ci` and `GET /api/ci/failure`. It reads pytest, `go test`, `cargo test`, jest and vitest output, and error lines otherwise. JUnit files are not read yet. On the three newest failed runs of 11 public repositories, 25 of them not used while building it, answers were a median of 19 lines (at most 110) against logs of a median of 858 lines, 156 times smaller in characters. | Watches, structured results parser ([§8.1](04-build-test-ship.md#81-integrated-language-aware-ci-d1)) |
| L9 | **The full suite where it decides something.** As a release owner, I want the full suite to run where a deploy is decided, and PRs gated on verification, so safety doesn't depend on the affected-test graph. | A policy in `.gittem/ci.yaml` names which branches gate on verification plus affected jobs, and where the full suite runs. gittem reports **escapes**: failures the full suite found that the PR's verification missed, with the reason. **Built, December 2026.** `.gittem/ci.yaml` on the base branch has `verified_skips` and `full_suite`, and `gm ci verified` honors them. Pushes never skip, and a file that doesn't parse skips nothing. In the offline L4 test, 4 of 4 policies held. `gm ci escapes` finds each workflow that went from green to red on the default branch, and the PRs merged in between. It says why each PR's checks missed the failure, and names a gittem verified result when one exists. Over the 14 days to December 18, 2026, prometheus/prometheus broke 12 times in 250 push runs. In 6, the PR passed but commits landed between its last run and the merge, so the merged code never ran before it landed. 3 passed on the PR's own commit. In 2, the failing job runs only on pushes, and in 1 the workflow didn't run on the PR. vitejs/vite broke 14 times in 192 push runs: 6 passed on the PR, 5 were that kind of merge skew, and 3 merged while CI was failing or running. One vite HMR test broke main 8 times. pytest-dev/pytest had no failures in 17. Two cases checked against GitHub by hand agreed. | Affected tests, periodic full run ([§8.1](04-build-test-ship.md#81-integrated-language-aware-ci-d1)) |
| L10 | **Flaky tests leave the gate.** As a platform owner, I want tests that pass on a re-run of the same commit to be found and quarantined with an owner, so "re-run until green" stops. | gittem scores flakiness from CI history. Quarantined tests still run but don't block, and each has an owner and an issue. **Built in part, December 2026:** `gm ci flaky` reads the failed attempt of every run that passed on a re-run, and agents are told when a failing test is on its list. Over 14 days of six public repositories, 64 runs failed and then passed on a re-run. In 32 of them the logs named the failing tests (all 23 for vite; 2 of 26 for ruff, whose Windows test jobs named none). **Quarantine, built later in December 2026:** `.gittem/quarantine.yaml` on the default branch lists tests, each with an owner and optionally an issue. `gm verify` passes a test step whose only failures are on the list, and `gm ci quarantined --log` does the same in a CI job. CI failure reports name the owner. A change's own entries don't count. 9 of 9 checks held in an offline test, a change that quarantined its own failing test among them. `gm ci quarantine` proposes entries from the CI flaky list, with owners from CODEOWNERS or the test file's history. For vite over 14 days, it proposed 5 tests that failed and passed on a re-run 2 to 6 times. Opening the issues is left to people. | GitHub Actions mirroring |
| L11 | **The slowest shard.** As a platform owner, I want to see each run's critical path and the shards that hold it up. | A run view showing setup against test time per job, and shard imbalance, with the suggested split. **Built in part, December 2026:** `gm ci times` shows each job's queued, setup and test time, and the jobs the run waited on. It compares the shards of one job and says how much sooner an even split by test time would finish, per run and across the slowest runs of two weeks. Over two days of pull request runs, it found two cases. In home-assistant/core, 10 test shards were uneven in 3 of 3 runs, and an even split would have finished a median 2m 22s sooner. In grafana/grafana, frontend unit test shard 1 of 16 was the slowest in 3 of 3 runs (3m 38s median). Shards slowed by a setup far longer than the others' are named apart: over 7 days of grafana runs, a first estimate of 12 minutes became 1m 56s once one shard's 11-minute setup was taken out. The **CI wait** page shows it. Not yet: the split itself, from recorded per-test times. | GitHub Actions mirroring |
| L12 | **Many agents, one machine.** As an operator running 4 to 8 agents, I want each one's local verification isolated and fast. | Per-worktree databases, ports and services. A verification queue that shares the machine's cores. Separate verifications never touch each other's data. **Built in part, December 2026:** verifications the hub runs (`gm verify --record`, the MCP tool `verify`) queue for a quarter of the cores' worth of slots (`GITTEM_VERIFY_SLOTS`), one per worktree at a time. With one slot, two verifications started together ran one after the other, and the second said it had waited 3.5 s. Not yet: per-worktree databases, ports and services inside a verification. | Worktrees, local services, jobs |

### 17.3 Trusting results from a laptop

A result that lets CI skip a job has to be as trustworthy as the job:

- **gittem runs the commands, not the agent.** The MCP tool and CLI can start a verification. Nothing lets an agent write or edit a result.
- **Results are bound to their inputs.** Each one records:
  - the tree hash;
  - the job's inputs hash: the files the job reads, its lockfiles and toolchain versions, and the command;
  - the result and the logs.

  A dirty worktree can't be verified.
- **Signed by the machine.** Each result is signed with the device's key from the team fabric ([§7.6](03-agents-and-devices.md#76-team-fabric-and-agent-coordination-c6)). CI accepts results only from the team's enrolled machines.
- **Spot checks.** CI reruns a random share of the jobs it would have skipped, 5% by default. A mismatch marks that machine's results untrusted until someone looks.
- **The full suite still runs where it decides a deploy** (L9).

### 17.4 Benchmarks: with gittem and without, on public repositories

The claims above are only worth what can be measured. The benchmark runs the same agent on the same tasks with and without gittem, on public repositories, and publishes the harness, the task list and the raw logs. It measures the whole loop from change to merge, not only one tool.

**Repositories.** Each has real CI, a test suite that takes minutes, and a stack teams use:

| Repository | Why |
|---|---|
| [PostHog](https://github.com/PostHog/posthog) | Django, Postgres and ClickHouse with a TypeScript frontend; a long, sharded CI |
| [Saleor](https://github.com/saleor/saleor) | Django, Postgres and GraphQL; one large pytest suite |
| [cal.com](https://github.com/calcom/cal.com) | a yarn monorepo with Next.js and Prisma |
| [next.js](https://github.com/vercel/next.js) | a pnpm monorepo with a very long CI |
| [gitea](https://github.com/go-gitea/gitea) | Go and TypeScript |

**Tasks are replayed pull requests.** For each repository, 20 merged PRs are picked before any run, by commit hash. Each changed 1 to 15 files of code and tests.

- **Start:** the agent starts at the PR's parent commit with the PR's issue or description. The PR's own tests are hidden.
- **Done:** the agent has an open PR whose required checks pass.
- **Correct:** the hidden tests pass and the full suite has no new failures, as in SWE-bench.

**The base keeps moving.** While a task runs, the commits that landed on the base branch between the PR's opening and its merge are replayed onto the benchmark's base. They land at their real relative times, compressed by a fixed factor. Conflicts and rebases happen as they did upstream.

**CI.** Running every task on real GitHub Actions is slow, costly and noisy, so most runs use a CI model:

- **Outcomes are real:** each required job's commands run at the pushed commit in a clean container.
- **Durations are sampled** from the upstream repository's own Actions history for that job: its p50 to p90, plus queue time.

A subset runs on real Actions in a fork to calibrate the model.

**Arms.** All use the same model, effort, machine and time budget.

1. **Baseline.** Claude Code with `git worktree add` and the repository's contributor docs. A `CLAUDE.md` says how to install, test and lint, and tells it to use `gh` to follow CI. This is a careful setup, not a straw man.
2. **gittem.** `gm worktree new`, `gm verify`, verified results with CI reuse, watches instead of polling, base-move impact and failure summaries.
3. **Ablations.** gittem without one piece at a time: without ready worktrees, without affected selection, without CI reuse, without watches, without failure summaries. This shows what each piece is worth.

Each arm runs with 1, 4 and 8 agents working on different tasks of the same repository at once. Contention for cores, ports and databases is part of the real cost.

**Metrics.**

| Metric | How it's measured |
|---|---|
| Change → green PR | Wall clock from task start to the last required check passing on the final commit |
| Waiting on CI | Time while a run was going and the agent had nothing else to do |
| Runs and failed runs per PR | From the CI model or Actions |
| Runner time per PR | Runner-minutes, the cost of CI |
| Tokens per task | Input, output and cache tokens from Claude Code's `--output-format stream-json`. Split by what they were spent on: checking CI, reading logs, reading code, editing, setting up the environment |
| Tool calls | In total, and those only checking status |
| Correct | Hidden tests pass, and no new failures in the full suite |
| Escapes | Failures the full suite found that verification or affected selection missed: the safety cost of skipping |
| Ready worktree | Time and disk, from the worktree benchmark ([worktrees](../guide/worktrees.md)) |

**Fairness and reporting.**

- Each task runs three times per arm, because agents vary.
- Results are medians with 95% intervals, per repository and overall.
- Losses are reported too: tasks gittem made slower, and escapes.
- The task list, the harness, the CI model's durations and every transcript are published, so anyone can rerun it.

**What we expect to show**, as hypotheses the benchmark tests, not claims:

- Runs per PR fall from about 2 to under 1.3.
- Change → green falls by at least a third.
- Tokens spent checking CI and reading logs fall by at least 80%.
- Escapes stay under 1 in 100 tasks.

### 17.5 Build order

1. **L1, the CI wait report.** It needs only data gittem already mirrors, and it tells each team whether the rest is worth it.
2. **L2 `gm verify` and L8 failure summaries.** Together they give fewer runs per PR and fewer tokens per failure.
3. **The benchmark harness:** replayed PRs on two repositories, arms 1 and 2. Then each later piece is measured as it lands.
4. **L3 and L4,** verified results and CI reuse, with the trust model in §17.3.
5. **L6 base-move impact and L7 parked agents.**
6. **L10 flaky tests and L11 critical path.**
7. **L9 policy and escape reporting,** before any team removes a gate.
