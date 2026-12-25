# Work in flight: what's happening right now

These pages answer "what is being changed, by whom, and is any of it about to go wrong?". They matter most when several agents work in parallel, each in its own git worktree.

![The Conflicts page: two agents, Codex and Claude Code, changed the same line of one file](../images/conflicts-light.webp)

| Page | URL | Question it answers |
|---|---|---|
| [Worktrees](#worktrees) | `/worktrees` | What is every checkout of this repo doing? |
| [Pull requests](#pull-requests) | `/pulls` | What is open on GitHub, and is CI green? |
| [Conflicts](#conflicts) | `/conflicts` | Which pieces of work will collide when they merge? |
| [Watches](#watches) | `/watches` | Tell me (or my agent) when something happens. |
| [Jobs](#jobs) | `/jobs` | Run a command on the best machine and see its output. |
| [Left behind](#left-behind) | `/effects` | What did agents start, publish or hold that's still there? |
| [CI wait](#ci-wait) | `/ci-wait` | Where does the time go between push and merge, and which tests are flaky? |

The hub keeps all of this current on its own. It watches every project and its git worktrees for file changes (FSEvents / inotify), and reindexes once writes go quiet. Git always runs read-only (`GIT_OPTIONAL_LOCKS=0`, fsmonitor off), so watching someone's checkout never touches it.

A worktree nobody writes to costs nothing: git is asked about a checkout only after something in it changed, and only about the changed files. Files git ignores don't count. While nobody uses the hub (no page open, no agent or command asked for 10 minutes, no watch), it doesn't recompute conflicts and looks up pull requests every 5 minutes. The next look brings both up to date first.

## Worktrees

**Question:** what is every checkout of this repo doing right now?

**What you see:** one row per git worktree of the project, with:
- branch and the subject of its HEAD commit;
- ahead / behind the default branch;
- uncommitted changes (the first 50 files);
- last write, from the file watcher, and **active** if it was written to in the last 2 minutes;
- the agent that made it, from its location (Claude Code, Codex, Conductor, Cursor, Orca, pico, and others);
- its pull request (open, draft, merged or closed), looked up by branch name;
- for worktrees gittem made or set up: who asked for it, how long it took, and its local services' port offset.

Filters: **All**, **Active now**, **Uncommitted changes**, **PR merged**, plus a text filter (`/worktrees?q=<text>` opens it prefilled).

Each row also shows:
- a **conflict badge** ("2 conflicts" or "rebase") when the worktree will collide with other work or with its target. It opens Conflicts narrowed to that worktree;
- the **PR chip**, which opens that PR on Pull requests;
- a **bell**: click to watch the worktree (merged, closed, CI, reviews, new conflicts), click again to stop.

**New worktree**, **Remove** (in an open row), the **Template** line and the **Removed** list (with **Restore**) make and clean up worktrees from this page. How they work: [worktrees guide](worktrees.md). An open row also has **Run setup again** (env files, installs and the other setup steps) and **Stop its services** (what gittem started there).

An open row shows what's known about its change, the same answers agents get:
- whether [the base moving](#the-base-moved-does-it-matter) matters to it;
- the type and lint errors the change introduced, with **check now**;
- its last failing test run, each failure [labelled](../reference/cli.md#gm-failures) as this change's, the base's, flaky or this machine's;
- whether it has the [changelog entry](changelog.md#the-check) it needs;
- its [verified result](../reference/api.md#verified-results-apiverify-apiverified);
- on the main checkout, what the change reaches: the files it touches and reaches, the tests to run and why each one runs.

**How to act:** "PR merged" lists worktrees whose work has landed. Open one and click **Remove**: uncommitted changes go to the trash with it, so nothing is lost. `gm worktree clean` removes every landed worktree that has nothing uncommitted.

**Agent and CLI:** the `worktrees` MCP tool and [`gm worktree`](../reference/cli.md#gm-worktree) make and remove worktrees. The `conflicts` MCP tool includes worktrees as pieces of work. API: `GET /api/worktrees` ([reference](../reference/api.md#worktrees-apiworktrees)) and the [lifecycle routes](../reference/api.md#worktree-lifecycle).

**Limits:** the PR is matched by branch name, so a worktree whose branch name differs from the PR's head branch shows no PR.

## Pull requests

**Question:** what is open on GitHub, what just merged, and why is CI red?

**What you see:** a mirror of the project's GitHub repository (from its `origin` remote):
- open pull requests, with checks state, review decision and branch;
- recently merged or closed pull requests;
- open issues;
- project boards, with open items per status column.

Each open PR row also has a **conflict badge** when it will collide with other work, a **bell** to watch it, and, when checks fail, a link from the checks icon to that branch's CI runs on [Jobs](#jobs). **Ready?** says whether it's ready to merge by the repository's rules, and what's left: what needs the author, what's still running, unresolved review threads. **Why failed?** (when checks fail) shows the failed jobs, the failing tests and the log lines around them, as agents get them from `ci_failure`. `/pulls?q=<text>` opens the list filtered, and `&state=recent` opens the merged-or-closed list.

The old URL `/forge` redirects here.

**How it reads GitHub:** with `GITHUB_TOKEN`, `GH_TOKEN`, or the `gh` CLI's sign-in. The page says which one it used, never the token. Data is cached for 60 seconds and refreshed in the background. If GitHub can't be read, the page shows the error and keeps the last good data. Project boards need the `read:project` scope: `gh auth refresh -s read:project`. Everything else works without it.

**Similar**, on an issue or a pull request, and **Already filed?** beside the issue filter, look for [the same work done twice](#the-same-work-twice).

**Agent and CLI:** MCP `github {kind?: pulls|runs|issues|boards, q?}`. API: `GET /api/forge` ([reference](../reference/api.md#github-apiforge)).

**Limits:** GitHub only. A clone of a local checkout follows that checkout's `origin`.

### The same work twice

**Question:** has someone filed this already, or started on it?

Two agents given the same issue both fix it, and a bug gets filed for the third time. With [gittem's hooks](context.md) installed, an agent hears of it without asking:

- **When it starts on an issue** (the prompt or the branch names one): who is on it. An open pull request that closes it, another agent's session of the last two hours, another worktree with a branch for it, a teammate's branch, a claimed board task, the person it's assigned to.
- **Before `gh issue create`**: the issue or pull request that says the same, when there's a near match.
- **Before `gh pr create`**: another open pull request for the same issue, or one that was merged for it since the branch began.

It tells, and never refuses. The agent or you decide whether it's the same.

```
$ gm similar --number 412
#412  Login fails after a day (open)
  on it: pull request #431 "fix: renew the session" by ann (open)

#398 Session renewal throws TokenExpired
    closed issue, https://github.com/acme/app/issues/398
    shares: TokenExpired, renewSession
```

**How it compares:** by the words two texts share, the rare ones counting most and the title more than the description. A duplicate or a pull request leads to the issue it's for. No model reads anything, and nothing leaves your machine but the reads from GitHub. So it finds an issue that names the same function or error, and misses one that says the same in other words.

**What it covers:** the latest 3,000 open issues and 500 open pull requests, and those closed in the last 90 days (1,000 issues and 500 pull requests). They are read once, then only what changed, and kept in `~/.gittem/cache/similar/`, readable only by you.

**Measured** on nine public repositories, 25 December 2026, with 120 issues of the last four months that people closed as duplicates, each asked about as if it were about to be filed:

| | |
|---|---|
| The original is among the first three | 50 of 120 (42%) |
| Of the 88 whose original gittem had read | 57% |
| On the four repositories the ranking wasn't tuned on | 19 of 69; of the 41 read, 46% |
| The original is named to the agent unasked | 8 of 120 |
| It speaks on an issue nobody marked as a duplicate | 19 of 360 (5%); some of those are the same work all the same |
| Time for an answer | 6 ms, after a first read of 4 to 20 seconds |

So search before you file: silence doesn't mean that there is none. On a repository with far more than 3,000 open issues, older ones aren't found (VS Code has 17,000, and 16 of 40 originals had been read). [How it's measured](https://github.com/picolayer/gittem/tree/main/bench/features).

A branch is for an issue when its name says so: `412-fix-login`, `ann/412-fix-login`, `fix/issue-412`, `gh-412`.

**Agent and CLI:** [`gm similar`](../reference/cli.md#gm-similar), MCP [`similar`](../reference/mcp.md#similar), `POST /api/similar`. `similar = false` under [`[context]`](../reference/config.md) turns the hints off.

## Conflicts

**Question:** which pieces of in-flight work will conflict when they merge, and which need a rebase now?

**What you see:**
- **Likely conflicts:** pairs of work that change the same lines (risk high), both add the same file with different content, or both change a file git can't merge, such as an image.
- **Needs a rebase:** work whose target branch already changed the same lines since it started.
- **Hotspots:** files that three or more pieces of work change, with advice for the kind of file (lockfile, changelog, generated file, registry, migration, plain file).
- **Breaks:** work that removes or renames a function, class or constant that other work starts using. Both merge cleanly, and the second one doesn't build. Also here: two that add the same new name, and [parallel migrations](#parallel-migrations).
- **Regenerated on merge** (under Hotspots): generated files several pieces of work change, where [conflicts in them resolve themselves](checks.md#generated-code). They aren't counted as conflicts.
- **In flight:** every piece of work and the files it changes, so you can see who is editing a file.

A "piece of work" is a worktree (uncommitted edits and untracked files included) or an open pull request whose branch has been fetched. A worktree whose PR is already merged or closed, and that has no new uncommitted changes, is finished and left out. On the monorepo, that removed 17 finished worktrees and dropped "needs a rebase" from 19 to 11.

Every work name links to its worktree or PR. `/conflicts?work=<id>` (what the badges on Worktrees and Pull requests open) narrows the lists to one piece of work.

### How prediction works

1. **Per-target diffs.** Each piece of work is compared with the branch it merges into. For a PR that is its base branch. For a worktree it is the long-lived branch it started from most recently (`origin/develop`, `origin/main`, ...). Work aimed at different targets is never paired. Diffs come from `git merge-base` and `git diff -U0`.
2. **Line shifting.** Each hunk is moved into the target's current line numbers, using the target's own changes since the merge base. Two branches that started at different points therefore compare like with like.
3. **Overlap.** Two changes conflict when their line ranges overlap or touch (git also conflicts on adjacent lines). Changes to different parts of one file are listed as low risk: they merge cleanly. A file one side renamed is compared under its old name, as git does.
4. **Hunk hashes.** Each hunk carries a hash of its text. The same edit on both sides, as with a cherry-pick or a stacked PR, doesn't count as a conflict.
5. **Files without lines.** Git can't merge an image, a font or another binary: whoever merges second throws one version away. Two that change one conflict, unless both end with the same content. Files with `-merge` or `merge=binary` in `.gitattributes` count the same way, and files with `merge=union` never conflict.
6. **Rebase marking. If one side already conflicts with its own target in a file, the overlap in that file is marked `rebase`: rebasing comes first, and it may change the picture.
7. **Breaks.** Each diff's removed lines are read for what they define (`def`, `fn`, `fun`, `class`, `function`, `func`, `struct`, top-level `const`, a C function or `#define`, and the like), and its added lines for the names they use. A name one piece of work stops defining and another starts using is a break. Only names of four letters or more that the project defines once count, so a common method name isn't mistaken for another one's; a definition removed and added again was changed or moved, not removed.

Each pass is cached per piece of work and per target diff, and reruns only when a worktree, PR or target moves. A piece of work with more than 1,500 changed files (a rename or a reformat) is listed with its files but not compared line by line.

**Measured** on a large production monorepo with 117 pieces of work (33 worktrees, 84 PRs): a cold pass takes 12 s in the background. Scored against real merges (`git merge-tree` in a throwaway mirror: merge A into the target, then B on top) on 69 PR pairs, pair-level precision is 85% and recall is 100%. File-level: 82% precision, 100% recall. In practice it doesn't miss real conflicts, and about one warning in seven is a pair that would have merged cleanly.

**How to act:**
- A likely conflict: land the smaller change first, or keep edits out of the shared line ranges.
- Needs a rebase: rebase onto the target now, while the conflict is small.
- A hotspot: follow the advice shown. For a lockfile, that usually means regenerating it after rebasing, not merging it by hand.
- To be told when a new conflict appears, add a [watch](#watches) with the `conflict` event.

**Agent and CLI:** MCP `conflicts {paths?}`. Without `paths` it answers for the agent's own work (found from the directory `gm mcp` runs in) plus the top likely conflicts and hotspots. With `paths` it says who is changing each path. API: `GET /api/conflicts?paths=&here=` ([reference](../reference/api.md#conflicts-before-they-happen-apiconflicts)).

**Before removing something:** after an edit removes or renames a definition the branch started with, the agent is told who still uses it where its checkout can't show it: other worktrees and open pull requests that start using it, and the uses the target branch gained since the checkout branched. `find_references` ends with the same list. A watch with the `conflict` event fires for a new break, and an agent's session starts with the breaks its work is part of.

**Two agents writing the same helper:** when two pieces of work aimed at the same branch each add a definition of one new name in the same folder (two agents each writing `parseRows` next to each other), whichever merges second defines it twice, or keeps a second copy. The Conflicts page lists the pair under **Breaks**, each agent is told after the edit that adds it (and at session start), with where the other one's is, and a watch's `conflict` event fires.

### Parallel migrations

Two branches each add a database migration after the one that was last when they started. Git merges both without a conflict and each passes CI, but together the history has two heads, and the deploy fails. gittem reads the migrations each piece of work adds, uncommitted ones included, and says so while both are in flight:

> `add-stock` (PR #41) also adds an Alembic migration after `b2`: `db/versions/d3_stock.py`; yours is `db/versions/c3_isbn.py`. […] Whichever merges second changes its own; if it's yours: in `db/versions/c3_isbn.py`, set `down_revision = "d3"` (it is `"b2"`).

Once one has merged, the other is told the same about its base, before and after it rebases, until its migration is moved. gittem names the change and doesn't make it.

| Migrations | Two in one place |
|---|---|
| Alembic | The same `down_revision`, single or in a tuple; an environment's `versions` folders count as one history |
| Django | The same dependency within the app |
| Numbered SQL files (`0042_isbn.sql`, `V42__isbn.sql`, `000042_isbn.up.sql`), Drizzle, goose's Go files | The same number in one folder |
| Timestamped files run by Flyway, goose, golang-migrate or the Supabase CLI | A timestamp earlier than one the base already has, which these tools refuse or skip |

Several heads are often fine, so these aren't reported: branches that add after different heads; a branch started with `branch_labels`; a change that joins the heads with a merge migration or squashes the ones it replaces; a history whose base already has a fork nobody joined; and timestamped migrations that run in any order (Rails, Laravel, Prisma, plain SQL). A parent worked out in code (`down_revision = latest()`) isn't guessed.

The pair is on the Conflicts page under **Breaks**, with each side's change. Agents hear it after the edit that adds the migration, at session start and before they stop, and the `conflicts` tool lists it under `migrations`. A watch's `conflict` event fires for both branches. [`gm base`](../reference/cli.md#gm-base) says it for the base, with no hub running.

**While the agent works:** after each edit, by an edit tool or a shell command, the agent is told when other work in flight changes the same file and whether it's the same lines. Before it stops, it's told when the branch it merges into moved and changed the same lines as its change, with the rebase command, so the conflict is resolved now, by the agent that made the change.

**Limits:** conflicts are textual, from diffs. Breaks are found by name, for definitions written on one line: a removal that changes behavior without changing a name isn't detected. A PR is only compared if its branch has been fetched.

## Watches

**Question:** tell me, or my agent, when something happens to a piece of work, so nobody has to poll.

A watch names a target: a PR number, a branch or a worktree. With no target, it watches the whole project (for project-wide events such as `ci_failed` or `job_failed`). It also names the events it wants:

| Event | Fires when |
|---|---|
| `merged`, `closed`, `reopened` | the PR changes state |
| `ci_failed`, `ci_passed` | the last commit's checks or a workflow run finish |
| `approved`, `changes_requested` | a review decision changes |
| `conflict` | a new high-risk overlap or rebase conflict appears for that work |
| `base_moved` | the target branch moves. A watch on a worktree with a change of its own is told what a rebase would bring in: [does it matter?](#the-base-moved-does-it-matter) |
| `job_failed`, `job_succeeded` | a job finishes |
| `message` | a teammate or their agent writes to you, or to that branch ([Team](team.md#messages-people-and-agents-talk)) |
| `board` | a task is added to the team board, or a task you created or hold is claimed or updated |
| `diagnostics` | the hub's check after an edit finds more type or lint errors in a worktree than before ([diagnostics](checks.md#type-and-lint-errors-gm-diag-and-diagnostics)) |
| `ready`, `not_ready` | the pull request is [ready to merge](ci.md#ready-to-merge), or something needs its author first |

The default set is `merged, closed, ci_failed, ci_passed, approved, changes_requested, conflict, message`.

**Where events come from:** GitHub events are transitions between snapshots of the PR and its runs. The hub polls GitHub every 30 seconds for projects that have a watch. A watched PR that isn't open is looked up by number, so watching an already-merged PR fires at once. Conflict events come from the conflict report, job events from the job system.

**What you see:** the active watches (target, events, who is watching, expiry), the recent events, a **New watch** form, and a link to this section. The page doesn't repeat the ways to be woken; they are [below](#three-ways-to-be-woken). On Worktrees and Pull requests, the bell on each row watches it in one click.

### The base moved: does it matter?

When the default branch moves, the hub traces what it gained since each watched worktree branched off, and the worktree's own change, through the code index to the test files each reaches. A watch on that worktree (or its branch) gets one `base_moved` event that says which of these it is:

| Verdict | Title | What to do |
|---|---|---|
| Disjoint | `main moved (3 commits, 5 files): nothing it changed reaches your change or its tests` | Nothing yet. A verified result for the worktree's commit still holds after a rebase, and the event says so. |
| Tests | `… it reaches 2 of the 9 test files your change reaches` | After a rebase, run those test files again (they're named). Rebase early. |
| Same files | `… it changed 1 file you changed too` | Rebase now, while the difference is small. |
| Everything | `… it can affect every test` | It changed dependencies or test configuration: rebase and run the full suite. |

Watches on other targets, or on the whole project, get the move itself (`main moved to 1a2b3c4d`). The MCP tool `conflicts` and `GET /api/base-impact?cwd=` give the same answer on demand.

The base only moves here when someone fetches it, so the hub does: every 5 minutes it fetches the default branch, `develop`, `dev` and `staging` (or the branches `branches: keep_current:` names), and fast-forwards a local copy that is only behind and checked out nowhere. A branch that falls behind is told how far, and to rebase once it's 30 commits behind, is missing a commit 3 days old, or changed a file the base changed too: in the agent's context at the start of a session and when it gets worse, and on demand with [`gm base`](../reference/cli.md#gm-base) or the `base` tool.

### Changes a merge would drop

A branch deletes `src/parse.py`; meanwhile someone fixes a bug in it on `main`. The merge conflicts once, the deletion is kept, everything is green, and the fix is gone unless someone carries it to where that code went. gittem asks about it before and after that merge, naming the commit: in `gm base`, in the `conflicts` tool, before an agent stops, in the ready-to-merge answer and on the worktree's row. See [`gm base`](../reference/cli.md#gm-base).

### Three ways to be woken

1. **`gm wait` (a shell command that exits).** Run it as a background command; the agent resumes when it exits.

   ```sh
   gm wait --pr 123 --until merged,ci
   gm wait --pr 123 --until ready     # ready to merge as the repository defines it, or what needs you
   ```

   Exit codes: `0` on the event, `2` if it was a failure (CI failed, changes requested, a conflict, a job failed, not ready), `124` on `--timeout`. `--until` accepts the event names plus the shorthands `ci` (both CI events), `review` (both review events), `ready` ([ready to merge](../reference/cli.md#ready-to-merge): CI, the required reviews, threads answered) and `any`. It survives hub restarts, because the watch is stored on the hub, and what happened while the hub was down fires once it is back.

2. **MCP `wait_for` (a long-poll from the agent).** The call blocks until the event, for up to 590 seconds (default 540). On timeout it returns a watch id and a `since` value: call again with them to keep waiting without missing anything in between.

3. **A wake command (a job the hub runs).** Give the watch a `wake` shell command. When the watch fires, the hub runs it as a [job](#jobs). The event is passed in environment variables, never pasted into the command:

   | Variable | Value |
   |---|---|
   | `GITTEM_EVENT_KIND` | the event, e.g. `ci_failed` |
   | `GITTEM_PR` | the PR number, or empty |
   | `GITTEM_EVENT_SEQ` | the event's sequence number |
   | `GITTEM_EVENT_B64` | the whole event as base64-encoded JSON |

   For example, to resume a Claude Code session when CI fails:

   ```
   watch { "pr": 123, "events": ["ci_failed"], "wake": "claude -p \"CI on #$GITTEM_PR: $GITTEM_EVENT_KIND. Fix it.\" --resume <session>" }
   ```

   **Park** does this for the agent: `watch { "resume": true }` from the agent's worktree. The hub knows which Claude Code session works there from gittem's hooks, and fills in a wake command. That command resumes the session in its worktree, with a prompt naming the event kind and PR. The event's text stays in the environment. The events default to `ci_failed`, `changes_requested` and `conflict`. The agent can then stop waiting and start its next task in another worktree. The node that runs the wake job needs `claude` on its `PATH`. The resumed session runs headless (`claude -p`) with its usual permission settings, so anything they don't allow is refused rather than asked. Parking before the hooks have seen a session in that worktree is refused, and so are agents other than Claude Code; give `wake` for those.

   Wake jobs don't trigger watches themselves, so a wake job that fails can't start a loop.

Watches live in `~/.gittem/hub-watches.json`. They expire after `hours` (default 24, max 168), or after the first event with `once`.

**Measured:** a job failure woke `gm wait` in 0.21 s.

**Agent and CLI:** MCP `watch` and `wait_for`, CLI `gm wait`. API: `POST/GET /api/watches`, `GET /api/watch/events` ([reference](../reference/api.md#watches-wake-an-agent-when-something-happens-apiwatches)).

**Limits:** GitHub events can arrive up to about 30 seconds late, because they come from polling.

## Jobs

**Question:** what ran, did it pass, and can I run this command on the best machine?

**What you see:** one history, newest first, of two kinds of job:
- **On your machines:** commands run by gittem, with status, node and why that node was picked. Selecting one streams its log.
- **GitHub Actions:** the project's CI runs, mirrored from GitHub. Selecting one shows its status, duration, trigger, branch and commit, the same workflow's recent runs, and the latest run of every workflow. Full logs open on GitHub.

Filter the history with **All**, **Your machines** or **GitHub Actions**, or by text. `/jobs?source=ci&q=<branch>` opens one branch's CI runs; a PR's failing-checks icon links there. The header shows the CI pass rate over the latest runs. CI runs were on Pull requests before; `/pulls?tab=runs` redirects here.

Jobs run in the project selected in the top bar.

**How to act:** type a command and pick a node, or leave **Auto (placement policy)**. Cancel a running job from its row.

- **Placement.** Auto picks an always-on machine you own (desktop or server) first, then a cloud node, and a laptop last. Among equals, it prefers a node that has a checkout of the project, then the one with fewer running jobs and lower CPU. It skips nodes that don't have the command's tool (`cargo`, `pnpm`, `uv`, `python3`, `go`, `docker`, `git`, ...). Each job records the reason, for example "auto: mac-mini is always-on machine you own (preferred), idle, has `cargo`".
- **Where it runs.** In the node's `--workdir` if that is the project's checkout. Otherwise the node syncs a snapshot of the project from the hub (only changed files move). `git` commands need a real checkout.
- **Affected tests.** A job with `affected` runs only the tests the current change affects (see [`gm test`](../reference/cli.md#gm-test)). If nothing is affected, no job is created.
- **Wake jobs.** Jobs started by a [watch](#watches) are tagged "wake · <event>". Their command starts with `export GITTEM_EVENT_KIND=...`.
- **Secrets.** When the project has a [secrets policy](secrets.md), pick a stage and the command runs with its secrets (`gm run --stage`). Jobs an agent asked for show **by <agent>** and run under agent rules: see [jobs and local services](secrets.md#jobs-and-local-services).
- **Stopping.** Cancelling a job stops everything it started. When a job ends, anything it left running in the background is stopped too. Long-running processes belong in [local services](local-services.md).

**Agent and CLI:** MCP `run_job {command, node?, affected?, base?, stage?}` waits up to 10 minutes and returns the job with the last 200 lines of output. MCP `github {kind: "runs", q?}` lists CI runs. CLI `gm test` runs affected tests locally. API: `POST /api/jobs`, `GET /api/jobs/:id?wait=` ([reference](../reference/api.md#routes)).

**Limits:** a job is a shell command; there is no pipeline definition yet. Nodes are described in [system.md](system.md#nodes).

## Left behind

**Question:** what did agents start, publish or hold that's still there?

**What you see:** every lasting effect of an agent's commands, newest first: servers and containers still running, ports held, packages installed, branches pushed, pull requests opened, messages sent, and the hub's watches and jobs agents started. Each shows who did it, in which session and folder, and the command that undoes it; leftovers (still running or holding something) are marked and counted at the top. **Mark done**, **Remove watch** or **Cancel job** closes one, and gittem closes a container, worktree, branch or database it finds gone. **Open** and **With what was undone** switch between what's still open and everything. The CLI shows the same with [`gm effects`](../reference/cli.md#gm-effects), and an agent is told at its stop what it left running.

## CI wait

**Question:** where does the time go between push and merge, and which tests are flaky?

**What you see:** for pull requests merged in the last 7 to 90 days, the wait from push to merge split into CI running, CI queued and waiting for review, with the longest waits, the authors and workflows, what the slowest runs waited on, and uneven shards. Below: where the slowest runs' time went by job, failures on the default branch that the merged PRs' checks missed, and the **flaky tests**: tests that failed and then passed on a re-run of the same commit, how often, in which jobs, with the last failed run, and the tests quarantined on the default branch.
