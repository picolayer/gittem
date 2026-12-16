# gittem workflow benchmark stories

Realistic user stories for comparing gittem with the standard git workflow ([§8.18](../docs/spec/04-build-test-ship.md#818-workflow-benchmarks-proving-gittem-is-faster-d18)). Each story has:
- **who** is doing it
- **the task**
- **baseline:** the common process done well, the way a competent team runs GitHub Actions or GitLab CI today
- **gittem:** the same task with gittem
- **metrics**
- **needs:** the gittem capabilities involved
- **status:** measurable today (`run.py` story id), partially measurable, or blocked on a named feature

Metric names:
- **T** wall time to a green result (or to the answer)
- **CPU** CPU seconds spent
- **B** bytes transferred
- **ctx** context bytes an agent had to read (≈ tokens × 4)
- **waits** the number of times a person waits or switches context

Some stories are here because gittem won't help much, and they say so. The harness can only measure what the MVP does. The status column is the honest gap list.

## Personas

| id | persona | setup |
|---|---|---|
| P1 | Solo developer | MacBook plus an always-on Mac mini at home. GitHub for hosting, GitHub Actions for CI. |
| P2 | Startup team of 5 | Uses Claude Code and Codex agents. About 10 agent PRs a day. GitHub Actions with rust-cache and pnpm cache. |
| P3 | Monorepo team | 40 engineers, a Rust + TS monorepo with about 2 GB of source and 8 years of history. Self-hosted runners. |
| P4 | Agent fleet | 20 or more background agents working in parallel on one repo, on 3 owned machines plus cloud burst. |
| P5 | Robotics / firmware team | Cross-compiled firmware, hardware-in-the-loop (HIL) rigs in a lab, about 50 field robots. Jenkins. |
| P6 | Team migrating from GitHub Actions | 30 workflows, matrices, reusable actions, caches, secrets. |

## Summary

| id | persona | story | status | `run.py` |
|---|---|---|---|---|
| S01 | P1 | Run the Rust test suite on the Mac mini after a small change | **measurable** | `remote-test-rust` |
| S02 | P1 | Type-check the web app on another machine after a small change | **measurable** | `remote-test-ts` |
| S03 | P1 | A new machine gets the code and runs the tests for the first time | **measurable** | `code-sync`, cold rows of `remote-test-rust` |
| S04 | P1 | Ship 5 small Rust features in a row, each green before the next | **measurable** (derived from S01 runs) | `remote-test-rust` |
| S05 | P2 | Agent: "where is X defined, who calls it, what breaks?" before a refactor | **measurable** | `symbol-lookup` |
| S06 | P2 | Agent gets oriented in an unfamiliar repo | partially | `orientation` |
| S07 | P2 | Agent runs a quick command on the best machine from its session | **measurable** | `dispatch` |
| S08 | P1 | After a one-line edit, the other machine has the new code | **measurable** | `code-sync` |
| S09 | P2 | Ten agent changes a day, each needs CI before merge | partially (per-change cost from S01) | – |
| S10 | P2 | A reviewer tries an agent's change before approving | needs workspaces + previews | – |
| S11 | P2 | Every agent follows the same team rules | partially | `agent-rules` |
| S12 | P3 | Change one leaf crate, run only the affected tests | needs affected-only CI | – |
| S13 | P3 | A fresh runner gets a large monorepo; then a one-file change | **measurable** (synthetic tree) | `snapshot-scale` |
| S14 | P3 | Code intelligence is ready after hub start and stays fresh after edits | **measurable** | `index` |
| S15 | P4 | 20 agents run tests concurrently on 3 machines | needs queueing + capacity-aware placement | – |
| S16 | P4 | Each agent gets an isolated workspace without a full clone | needs clone-free workspaces | – |
| S17 | P5 | Build firmware and run HIL tests on the lab machine with the rig | partially | – |
| S18 | P5 | Staged release to a test fleet of 20 robots | needs releases and deploy targets | – |
| S19 | P5 | Agent diagnoses a field failure from device logs | needs device telemetry | – |
| S20 | P6 | Import GitHub Actions workflows and prove parity | needs CI import + `env.yaml` | – |
| S21 | P6 | Keep GitHub; make the Mac mini a warm runner for existing workflows | needs warm GHA runner registration | – |
| S22 | P2 | A change whose CI is dominated by a 20-minute e2e suite | partially: gittem helps little here | – |
| S23 | P1 | Developer with a single laptop and no second machine | **measurable**: gittem only adds overhead | `remote-test-rust` (local row) |

Measurable today: 10 of 23 (S01–S05, S07, S08, S13, S14, S23). Partially measurable: 5 (S06, S09, S11, S17, S22). Blocked on features: 8.

---

## S01: Run the Rust test suite on the Mac mini after a small change
- **Who:** P1. The laptop is busy (or on battery), and the Mac mini is idle.
- **Task:** add a small function with a unit test, then run `cargo test --workspace` until it passes.
- **Baseline:**
  1. `git commit`, `git push`
  2. A GitHub Actions runner starts (queue time), does a fresh `actions/checkout` with depth 1, restores `Swatinem/rust-cache` (download and untar `target/`), runs `cargo test`.
  3. The developer watches the run page or waits for a notification.

  Fresh-clone mtimes force cargo to rebuild the workspace crates, even with a warm dependency cache.
- **gittem:** `POST /api/jobs` (or ⌘K → run, or MCP `run_job`) to the Mac mini node. The hub sends a snapshot of the working tree, with no commit or push. The node keeps `target/` warm between jobs, so cargo rebuilds incrementally.
- **Metrics:** T (POST/push to exit), split into checkout/sync, cache restore and build+test; CPU; B (push pack + clone pack + cache archive vs snapshot); waits: baseline 1 (wait on CI), gittem 1 (shorter).
- **Needs:** jobs on nodes ([§7.5](../docs/spec/03-agents-and-devices.md#75-device-fabric-your-devices-and-the-cloud-as-one-c5)), snapshot sync ([§7.1](../docs/spec/03-agents-and-devices.md#71-clone-free-work-c1)). Better with: affected-only tests ([§8.1](../docs/spec/04-build-test-ship.md#81-integrated-language-aware-ci-d1)) and the smart cache ([§5.4](../docs/spec/01-code-intelligence.md#54-smart-cache-a4)).
- **Status:** measurable (`remote-test-rust`).

  The local bare repo stands in for GitHub, and a local directory stands in for the runner. **Not measured:** runner queue time, network transfer, and runner start-up. These all favour the baseline in our numbers.

## S02: Type-check the web app on another machine after a small change
- **Who:** P1.
- **Task:** add a TS module to `web/src` and run a type check.
- **Baseline:** commit, push, fresh clone, `actions/setup-node` with the pnpm store cache, `pnpm install --frozen-lockfile`, `tsc`.
- **gittem:** a job on a warm node. `node_modules` persists in the node's snapshot directory, so `pnpm install` is a near no-op.
- **Metrics:** T, CPU, B.
- **Needs:** same as S01.
- **Status:** measurable (`remote-test-ts`).

  The pnpm store is the machine's own and already warm in every variant, so the baseline's store download isn't counted. This favours the baseline.

  Finding while building this: `web`'s `pnpm typecheck` script runs `tsc --noEmit` against a solution-style `tsconfig.json` with `"files": []`, so **it checks nothing**. The harness uses `tsc --noEmit -p tsconfig.app.json`.

## S03: A new machine gets the code and runs the tests for the first time
- **Who:** P1 adds the Mac mini, or a cloud node spins up.
- **Task:** go from nothing to green tests.
- **Baseline:** `git clone`, then build everything (a CI run with no cache).
- **gittem:** the node joins the hub, and the first job syncs a snapshot and does a cold build.
- **Metrics:** T, B, CPU.
- **Needs:** snapshot sync. Pre-warmed caches ([§5.4](../docs/spec/01-code-intelligence.md#54-smart-cache-a4)) would cut this a lot.
- **Status:** measurable (`code-sync`, and the `*-cold` rows of `remote-test-rust`).

  Expect parity: both sides compile every dependency, and gittem has no shared build cache yet.

## S04: Ship 5 small Rust features in a row, each green before the next
- **Who:** P1, or an agent working through a task list.
- **Task:** five small sequential features (function plus test). Each must pass before the next starts.
- **Baseline / gittem:** S01 five times.
- **Metrics:** total T across the 5 changes, and waits (5 vs 5). gittem's waits are shorter. With an agent driving, they are agent idle time.
- **Status:** measurable. The `remote-test-rust` reps *are* sequential features, so the report gives 5 × the median.

## S05: Agent asks "where is X defined, who calls it, what breaks?" before a refactor
- **Who:** P2. Claude Code is asked to rename or change a widely used function.
- **Task:** find the definition, all call sites and the affected files for 10 real symbols in the repo.
- **Baseline:** `rg -nw X`, then read the matched files. Agents typically read whole files; the harness also reports a frugal agent that reads only ±20 lines around each hit. One tool call per file read.
- **gittem:** MCP `symbol_context` by name: 1 call. Or `search_symbols` + `symbol_context`: 2 calls.
- **Metrics:**
  - ctx: bytes the agent reads
  - tool calls, which equal model turns and dominate real latency
  - latency per call
  - recall: references found by rg vs by gittem
  - resolution: whether the name lookup picked the intended definition
- **Needs:** code index and MCP ([§5.2](../docs/spec/01-code-intelligence.md#52-code-knowledge-graph-a2)). Precise references need SCIP/LSP ([§5.3](../docs/spec/01-code-intelligence.md#53-hosted-lsp-for-agents-a3)).
- **Status:** measurable (`symbol-lookup`).

## S06: Agent gets oriented in an unfamiliar repo
- **Who:** P2. A new agent session is started on a repo it hasn't seen.
- **Task:** learn the layout and the central files.
- **Baseline:** list the files, read the README, read the 5 most central files.
- **gittem:** `code_summary` plus `file_outline` for the same 5 files.
- **Metrics:** ctx, tool calls.
- **Status:** partially measurable (`orientation`).

  An outline does not replace reading the code you will change, so this is an upper bound on savings. The real test is an agent eval ([§7.9](../docs/spec/03-agents-and-devices.md#79-agent-evals-c9)) that checks task success with and without gittem, which needs the evals feature.

## S07: Agent runs a quick command on the best machine from its session
- **Who:** P2. An agent wants `cargo check` or `pytest -k foo` run on the Mac mini.
- **Task:** dispatch a trivial command and get the result back.
- **Baseline:** none that is equivalent. The agent runs it locally, or a person pushes and waits for CI (S01). We report local `true` as the floor.
- **gittem:** REST job on a node with a checkout, REST job on a snapshot node, and MCP `run_job`.
- **Metrics:** T. This is gittem's fixed overhead per job.
- **Status:** measurable (`dispatch`).

## S08: After a one-line edit, the other machine has the new code
- **Who:** P1.
- **Task:** propagate a tiny change to a machine that already has the code.
- **Baseline:** commit, push, `git fetch` + reset on the other machine. This transfers one small pack.
- **gittem:** the next sync job re-downloads the snapshot.
- **Metrics:** T, B.
- **Status:** measurable (`code-sync`). This is the main known weakness: snapshots are full tarballs every time.

## S09: Ten agent changes a day, each needs CI before merge
- **Who:** P2.
- **Task:** 10 agent PRs/day. Each gets CI on push, plus re-runs after review fixes (assume 2.5 CI runs per PR).
- **Baseline:** about 25 GitHub Actions runs/day: queue, fresh clone, cache restore, full tests. People context-switch to check results.
- **gittem:** 25 jobs on warm owned machines. Results land on the intent ([§6.1](../docs/spec/02-work-and-review.md#61-intents-not-prs-b1)).
- **Metrics:** daily CI wall time, CI minutes billed, waits.
- **Needs:** merge queue and intents ([§6.1](../docs/spec/02-work-and-review.md#61-intents-not-prs-b1)), GitHub status checks from gittem jobs ([§11.8](../docs/spec/07-integrations.md#118-github-and-gitlab-coexistence-f2)).
- **Status:** partially. The per-change saving is measured in S01; the daily total is 25 × that. The waits metric needs status reporting back to GitHub PRs.

## S10: A reviewer tries an agent's change before approving
- **Who:** P2. A reviewer wants to run the change.
- **Baseline:** `git fetch`, `git switch`, rebuild (cold or semi-warm), run. Then switch back, and the stash dance.
- **gittem:** open the change's workspace or preview environment; no local checkout.
- **Needs:** clone-free workspaces ([§7.1](../docs/spec/03-agents-and-devices.md#71-clone-free-work-c1)), ephemeral environments ([§8.4](../docs/spec/04-build-test-ship.md#84-ephemeral-environments-d4)), visual changes ([§8.13](../docs/spec/04-build-test-ship.md#813-visual-changes-for-web-d13)).
- **Status:** needs features.

## S11: Every agent follows the same team rules
- **Who:** P2. The team uses Claude Code, Codex and Cursor, with CLAUDE.md, AGENTS.md and `.cursor/rules` drifting apart.
- **Task:** each agent gets the full, consistent rule set.
- **Baseline:** each agent reads only its own file(s), and misses rules that live in the others.
- **gittem:** MCP `agent_rules` returns the unified rules plus inconsistencies.
- **Metrics:**
  - ctx
  - rules each agent misses
  - number of inconsistencies found
  - later: how often each rule fired and whether it helped
- **Needs:** unified rules ([§7.10](../docs/spec/03-agents-and-devices.md#710-unified-agent-rules-c10)). Rule-effect tracking needs agent telemetry.
- **Status:** partially measurable (`agent-rules`), and only when the target repo has instruction files. This repo has none, so the story is skipped by default. The real metric, fewer rule violations, needs agent evals ([§7.9](../docs/spec/03-agents-and-devices.md#79-agent-evals-c9)).

## S12: Change one leaf crate, run only the affected tests
- **Who:** P3.
- **Task:** a change in one of 60 crates.
- **Baseline:** full `cargo test --workspace` (or hand-maintained path filters).
- **gittem:** the graph selects the dependent crates and tests, and a periodic full run guards against mistakes.
- **Metrics:** T, tests run vs the suite, missed failures (must be 0).
- **Needs:** affected-only runs ([§8.1](../docs/spec/04-build-test-ship.md#81-integrated-language-aware-ci-d1)) and graph edges at crate/target level ([§5.2](../docs/spec/01-code-intelligence.md#52-code-knowledge-graph-a2)).
- **Status:** needs feature. The harness's `--repo fixture` workspace (a base crate plus dependents) is ready for it.

## S13: A fresh runner gets a large monorepo; then a one-file change
- **Who:** P3. Monorepos make clone time and size a real cost.
- **Baseline:** `git clone --depth 1` (or a cached mirror). Then `git fetch` for the change.
- **gittem:** a first snapshot sync, then the next sync after the change.
- **Metrics:** T, B, hub CPU.
- **Status:** measurable on a synthetic 10,000-file tree (`snapshot-scale`).

  It shows that full-tarball snapshots don't scale: every job re-sends and re-extracts the whole tree. Workspaces ([§7.1](../docs/spec/03-agents-and-devices.md#71-clone-free-work-c1)) and content-addressed sync are the fix.

## S14: Code intelligence is ready after hub start and stays fresh after edits
- **Who:** P3, P4. Agents query the index all day while code changes under them.
- **Baseline:** none (grep needs no index). This is gittem's own cost.
- **gittem:** index build at hub start, reindex after a change, symbol query latency.
- **Metrics:** T to ready, reindex T, query p50/p90 against the target in [§15](../docs/spec/09-roadmap.md#15-targets): context/impact p50 under 150 ms.
- **Status:** measurable (`index`). Reindex is a full rebuild today.

## S15: 20 agents run tests concurrently on 3 machines
- **Who:** P4.
- **Baseline:** 20 GitHub Actions jobs queue for hosted runners, or a self-hosted pool with a fixed concurrency.
- **gittem:** jobs are placed across the Mac mini, a desktop and cloud burst.
- **Metrics:** p50/p90 time to green per agent, queue time, machine utilization.
- **Needs:** job queueing, concurrency limits per node, capacity-aware placement, cloud burst through the compute broker ([§7.5](../docs/spec/03-agents-and-devices.md#75-device-fabric-your-devices-and-the-cloud-as-one-c5), [§11.6](../docs/spec/07-integrations.md#116-compute-broker-f6)).
- **Status:** needs feature. Today the hub dispatches every job immediately, and 20 concurrent cargo builds on one node would thrash.

## S16: Each agent gets an isolated workspace without a full clone
- **Who:** P4.
- **Baseline:** one `git worktree` or clone per agent: disk usage and build-cache duplication across N copies of `target/`.
- **gittem:** copy-on-write workspaces on the hub, synced to a runner when execution is needed.
- **Metrics:** time to create a workspace (target 50 ms p50, [§15](../docs/spec/09-roadmap.md#15-targets)), disk per agent, first build time.
- **Needs:** workspaces ([§7.1](../docs/spec/03-agents-and-devices.md#71-clone-free-work-c1)), disk hygiene ([§7.8](../docs/spec/03-agents-and-devices.md#78-disk-and-workspace-hygiene-c8)).
- **Status:** needs feature.

## S17: Build firmware and run HIL tests on the lab machine with the rig
- **Who:** P5.
- **Baseline:** a Jenkins agent with label `hil-rig-1`: the pipeline checks out, cross-compiles, flashes and runs tests. The flash tool and rig state are tribal knowledge.
- **gittem:** a job placed on the node labelled for the rig, using the synced snapshot. Artifacts are stored and logs streamed.
- **Metrics:** T, B (firmware image), flaky-rig rate.
- **Needs:**
  - node labels and manual placement (exists)
  - label-based placement rules
  - artifacts ([§8.2](../docs/spec/04-build-test-ship.md#82-artifacts-and-registries-d2))
  - device telemetry ([§8.16](../docs/spec/04-build-test-ship.md#816-device-and-service-telemetry-for-agents-d16))
- **Status:** partially. Dispatch to a specific node is measurable (S07). Artifact handling and placement by label are not built.

## S18: Staged release to a test fleet of 20 robots
- **Who:** P5.
- **Baseline:** a scripted Jenkins job pushes images through Mender or Balena, and people watch dashboards.
- **gittem:** a release from stored artifacts, deploy-target integrations, waves with health gates, progress reported back.
- **Metrics:** T to the full fleet, failed-device detection time, rollback time (target under 2 min).
- **Needs:** releases and deploy targets ([§8.15](../docs/spec/04-build-test-ship.md#815-releases-and-deploy-to-any-target-d15)).
- **Status:** needs feature.

## S19: Agent diagnoses a field failure from device logs
- **Who:** P5.
- **Baseline:** a person pulls logs over SSH or from the vendor console, pastes them into the agent and points at the code.
- **gittem:** an MCP telemetry query scoped to the release and device, correlated with the change that shipped.
- **Metrics:** T to root cause, ctx, number of human hand-offs.
- **Needs:** device telemetry for agents ([§8.16](../docs/spec/04-build-test-ship.md#816-device-and-service-telemetry-for-agents-d16)).
- **Status:** needs feature.

## S20: Import GitHub Actions workflows and prove parity
- **Who:** P6.
- **Baseline:** a hand rewrite into the new CI, with weeks of dual maintenance.
- **gittem:** `gm ci import`, then run both side by side with a parity report (steps, exit codes, artifacts by hash, durations).
- **Metrics:** % of steps native/adapted/needs attention, parity mismatches, migration time.
- **Needs:** CI import and `env.yaml` ([§8.14](../docs/spec/04-build-test-ship.md#814-cicd-migration-d14), [§8.7](../docs/spec/04-build-test-ship.md#87-same-environment-everywhere-d7)).
- **Status:** needs feature.

## S21: Keep GitHub; make the Mac mini a warm runner for existing workflows
- **Who:** P6, P1. They want speed without migrating.
- **Baseline:** GitHub-hosted runners: a fresh VM each time.
- **gittem:** one command registers a node as a self-hosted runner that keeps caches warm.
- **Metrics:** T per workflow run vs hosted, setup time (target: 1 command).
- **Needs:** stage 1 roadmap item "machine registered as a warm GitHub Actions runner" ([§14](../docs/spec/09-roadmap.md#stage-1-v0-local-across-your-machines-github-stays)).
- **Status:** needs feature. S01 gives a preview of the gain, because it is the same warm-node effect.

## S22: A change whose CI is dominated by a 20-minute e2e suite
- **Who:** P2. An honest counter-example.
- **Baseline:** checkout and cache restore take 1–2 min, then a 20-min Playwright suite.
- **gittem:** the same 20 min on a warm node. Only the setup minutes go away.
- **Metrics:** T. We expect a saving under 10% until affected-only selection ([§8.1](../docs/spec/04-build-test-ship.md#81-integrated-language-aware-ci-d1)) or sharding across nodes exists.
- **Status:** partially. The fixed saving per run is measured in S01; the conclusion follows from that.

## S23: Developer with a single laptop and no second machine
- **Who:** P1 without the Mac mini, or someone trying gittem on day one.
- **Baseline:** run `cargo test` in the terminal.
- **gittem:** a job on a node on the same laptop. That is extra work: a snapshot, plus a second `target/`, so double the disk use.
- **Metrics:** T overhead vs local, disk.
- **Status:** measurable (`remote-test-rust` compares `local-warm` with `gittem-node-warm`).

  gittem should never be much slower than just running the command. The code index (S05) is the only win here.
