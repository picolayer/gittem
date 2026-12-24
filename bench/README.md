# bench: workflow benchmarks (gittem vs the standard git process)

gittem claims to make shipping faster and agents cheaper. This directory checks those claims as **realistic user stories**: "a solo developer runs the Rust tests on the Mac mini after a small change", or "an agent finds everything that calls `X` before a refactor". Each story is measured against the standard git workflow done well, and the results decide what we optimize next. Spec: [§8.18](../docs/spec/04-build-test-ship.md#818-workflow-benchmarks-proving-gittem-is-faster-d18).

- [`stories.md`](stories.md): 23 stories across 6 personas, each with its status (measurable today, partially, or blocked on a named feature)
- [`run.py`](run.py): the harness. Python 3 standard library only.
- [`worktrees.md`](worktrees.md): gittem's worktrees against clove, worktrunk, gtr, wtp and rift on clove's benchmark, with the problems it found
- [`build-cache.md`](build-cache.md): compile caches shared between worktrees (sccache, ccache), and where they don't pay off
- [`context/`](context/README.md): gittem's code index and context against sgx, codegraph, codebase-memory-mcp, Graphify, GitNexus, repowise, gortex and Serena (spec §20.5, B1–B6)
- [`features/`](features/README.md): newer features on 17 pinned public repositories
- [`mutations/`](mutations/README.md): whether `gm test --affected` selects the tests that fail, on about 30 broken places in each of four public repositories
- [`index_compare.py`](index_compare.py): two gm binaries on one repository: whether about a thousand code queries get the same answers from both, and the memory and time each takes. Run it on a change to how the index is stored.
- [`../perf/ast/bench.py`](../perf/ast/bench.py): what reading code by symbol puts in an agent's context, against ripgrep and file reads, on five public repositories
- [gittem.com/benchmarks](https://gittem.com/benchmarks/): the published results of all of these, each against the alternatives, with where gittem is behind
- `results/latest.md` (generated locally, not committed): the latest results table. Raw data is in `results/<date>.json`.

## Run it

```sh
cargo build --release -p gm                      # the harness drives target/release/gm
python3 bench/run.py                             # all measurable stories on this repo (~4 min)
python3 bench/run.py --story remote-test-rust --reps 10
python3 bench/run.py --repo ~/src/some-repo      # another repo; it is copied, never modified
python3 bench/run.py --repo fixture              # synthetic Rust workspace, no external deps
python3 bench/run.py --quick                     # 2 reps, smaller synthetic monorepo
```

Options:

| option | what it does |
|---|---|
| `--story ID` | Run only this story. Repeatable. IDs: `remote-test-rust`, `remote-test-ts`, `code-sync`, `snapshot-scale`, `symbol-lookup`, `orientation`, `dispatch`, `index`, `agent-rules`. |
| `--reps N` | Warm repetitions (default 5). |
| `--cold-reps N` | Cold builds (default 1). |
| `--rust-cmd` | The build+test command (default `cargo test --workspace`). |
| `--ts-dir` | The pnpm project to type-check. |
| `--big-files` | Size of the synthetic monorepo (default 10,000 files × 8 KB). |
| `--gm` | The `gm` binary to drive. |
| `--tmp` | Parent directory for the workspace. |
| `--port` | First port to try for the bench hub (default 7450). |
| `--keep` | Keep the temp workspace afterwards. |

Requirements: `git`. Optional: `cargo`, `pnpm` and `rg` (ripgrep). Stories that need a missing tool are skipped and say so.

The harness never touches a running demo hub. It starts its own hub and nodes on a free port from 7450 up, with `GITTEM_HOME` inside a temp directory. It stops only what it started and deletes the temp directory at the end.

## Methodology

**Setup per run** (all inside one temp directory):
- `src/`: a copy of the target repo (tracked plus untracked-but-not-ignored files), committed as the first commit. It is the developer's working copy and the hub's project.
- `remote.git`: a bare repo that `src` pushes to. It stands in for GitHub.
- `ci/ws`: the CI runner's checkout. It is deleted and cloned fresh for every run, always at the same path, as on GitHub Actions, so cargo's cache fingerprints stay valid.
- A `gm hub` for `src`, plus `gm node`s started as needed. A node without `--workdir` runs every job in a snapshot synced from the hub. That is the "Mac mini that doesn't have the repo" case.

**Variants.** For the build+test stories (`remote-test-*`), each rep adds a new small feature: a function plus a unit test, or a new TS module. Each rep then runs:

| variant | what it does |
|---|---|
| `baseline-ci-cold` | Fresh `git clone --depth 1`, no dependency cache, build + test. A new runner or a cache miss. |
| `baseline-ci-cached` | Commit + push, fresh clone, untar the saved `target/` (as `Swatinem/rust-cache` does), then build + test. Fresh-clone mtimes make cargo rebuild the workspace crates, which happens on real CI too. |
| `gittem-node-cold` | The first job on a node that has never built the project. |
| `gittem-node-warm` | `POST /api/jobs` to the warm node. The hub tars and sends the working tree, and the node unpacks it over its snapshot directory, which keeps `target/` and `node_modules/`. |
| `local-warm` | The command in the developer's own warm checkout. This is the floor, and it is how we measure gittem's overhead (S23). |

The variants run in a shuffled order each rep, to spread machine noise. Every command is wrapped in `/usr/bin/time -p`, so the build's CPU time is measured the same way everywhere. The hub's and node's own CPU (snapshot tar/gzip and extraction) is added to the gittem rows, via `ps`.

**Metrics:**
- **time:** wall time from the first action (push, or `POST /api/jobs`) to the exit code. For gittem jobs, start and finish use the hub's timestamps (same machine, same clock).
- **CPU:** CPU seconds.
- **bytes moved:** for git, the pushed pack, the clone's object store and the cache archive. For gittem, the exact snapshot size.
- **tool calls:** how many tool calls an agent needs. Each one is a model turn.
- For the agent stories, **bytes** is the text the agent receives (context). Tokens ≈ bytes / 4, a rough estimate.

Results report the median, and the p90 when there are more than 2 samples.

## Caveats

Read these before quoting numbers.

1. **Everything runs on one machine.** The "CI runner", the "Mac mini" and the developer are directories and processes on the same box. So:
   - No network transfer time. GitHub clone, cache download and snapshot download are all local.
   - No runner queue or VM boot.
   - No hardware difference between the laptop and the Mac mini.

   Real GitHub Actions adds queue time (often 5–60 s), VM start-up, and a cache download that is typically several times slower than a local untar. **All of these favour the baseline here, so our baseline numbers are a lower bound.** We don't invent those costs. If you want to reason about them, use the measured **bytes moved** with your own bandwidth.
2. **The machine was shared.** Other builds may be running (load average is in the results header). Variants are interleaved to spread the noise, but p90s are wide on a busy machine.
3. **The repo is small.** This repo builds cold in about 20 s with a 1 GB `target/`, so CI setup overhead is a large share of the baseline. The gain from a warm node grows with dependency count and shrinks when tests dominate (S22).
4. **pnpm's store is shared.** Every variant uses the machine's warm pnpm store, so the baseline's store-cache download isn't counted (`remote-test-ts`). This favours the baseline.
5. **Cargo settings are the same everywhere.** Cargo defaults apply to all variants, incremental compilation included. Many CI setups set `CARGO_INCREMENTAL=0`, which would make the baseline slower.
6. **The synthetic monorepo compresses well.** `snapshot-scale` uses generated Rust-like files, which compress better than real code. Real snapshots would be bigger and slower.
7. **The agent stories measure context, not success.** Fewer bytes only matter if the agent still gets the task right. That needs agent evals ([§7.9](../docs/spec/03-agents-and-devices.md#79-agent-evals-c9)). Both ripgrep and gittem's index match references by *name* today.
8. **Derived rows are labelled `derived`.** Examples: "5 features = 5 × median" and the compact-JSON what-if. They are computed from measured runs, not measured separately.

## Optimization backlog (ranked by impact on the stories)

The numbers come from `results/latest.md` (generated locally, not committed) (10-core arm64 Mac, this repo, 5 reps).

1. **Incremental snapshot sync.** ✅ Done 2026-12-15: 19 s / 396 MB → 0.35 s / 3 KB per job on a 30k-file monorepo, deletes propagate. Stories: S01, S02, S08, S13; every sync job.
   - Every job re-tars, gzips, sends and re-extracts the **whole** working tree: `api.rs::repo_snapshot` builds the tarball and `node.rs::fetch_snapshot` unpacks it.
   - After a one-line change, git moves ~1 KB, while gittem re-sends 0.67 MB on this repo and 17.5 MB on the 10k-file synthetic monorepo, about 2,000× more.
   - Sync time grows with tree size: ~70 ms here, but **~3.4 s per job** at 10k files, against 0.3 s for `git fetch`.
   - Fix: content-addressed sync. The node reports what it has (a manifest of path → hash, or the last snapshot id), and the hub sends only changed files plus a delete list. Cache the manifest on the hub so the tree isn't re-hashed per job. This also fixes a **correctness bug**: files deleted on the hub are never deleted on the node, because extraction only overwrites. This is the first step towards workspaces ([§7.1](../docs/spec/03-agents-and-devices.md#71-clone-free-work-c1)).
2. **Shared warm build cache for new nodes.** Stories: S03, S15, S16, S21.
   - A new node's first job costs the same as a CI run with no cache: ~19 s vs ~21 s here, and minutes on real projects. gittem's warm-node win only exists after a node has built once.
   - Fix: seed a new node's `target/` from another node's dependency artifacts. As a stopgap, rsync `target/` from the hub or a peer keyed by `Cargo.lock` + toolchain. The real fix is the smart cache ([§5.4](../docs/spec/01-code-intelligence.md#54-smart-cache-a4)). This is also what makes per-agent workspaces affordable.
3. **Affected-only test selection.** 🟡 Selection done 2026-12-15 (`/api/code/changes`, MCP `detect_changes`): 0.97 recall on held-out history at 8.5% of tests. Not yet wired into jobs/CI. Stories: S01, S09, S12, S22.
   - With CI setup removed, the warm-node time *is* the build+test time (~2.7 s here, equal to `local-warm`). The only remaining lever is running less.
   - The index already has file-level edges. Start with crate/package-level selection: changed files → owning crates → reverse dependencies → `cargo test -p …`, with a periodic full run ([§8.1](../docs/spec/04-build-test-ship.md#81-integrated-language-aware-ci-d1)). `--repo fixture` is a ready test bed.
4. **Event-driven job completion in MCP `run_job`.** ✅ Done 2026-12-15: 504 ms → 6 ms (long-poll). Story: S07, and every agent-triggered job.
   - `mcp.rs` polls `/api/jobs/:id` every 500 ms, so even `true` takes **503 ms** through MCP, against **6 ms** for the same job via REST.
   - Fix: a long-poll endpoint (`GET /api/jobs/:id?wait=…`) or SSE. That saves ~0.5 s per agent job call. It also streams progress back instead of a 200-line tail at the end.
5. **Compact MCP responses.** ✅ Done 2026-12-15: ~190 KB → ~7 KB per `symbol_context` on a 22,000-file monorepo. Stories: S05, S06, and every agent session.
   - `symbol_context` returns pretty-printed JSON with a snippet per reference: a median of ~25 KB (≈6k tokens) per lookup. That is already 15× less than grep + read files (6× less than grep + ±20-line windows), but the compact-JSON what-if in `latest.md` shows 26% more is free.
   - Further fixes: group references by file, cap snippets, and paginate long reference lists ("175 refs in 26 files, first 30 shown").
   - Outlines (`file_outline`) are also verbose: 5 outlines plus the summary are 49 KB, against 200 KB for reading the files.
6. **Name resolution in `symbol_context`.** ✅ Done 2026-12-15: ambiguous names return candidates (or take a `path` filter). Story: S05.
   - Lookup by name takes the top fuzzy match. For names with several definitions (`rules`), it resolved the **wrong definition** in 1 of 10 lookups.
   - Fix: when a name is ambiguous, return all candidate definitions (or ask for a path) instead of guessing. Precise references (SCIP/LSP, [§5.3](../docs/spec/01-code-intelligence.md#53-hosted-lsp-for-agents-a3)) fix the reference sets as well. Name matching over-reports on common names (`label`: 236 rg hits in 48 files, 181 gittem refs in 27 files).
7. **Incremental reindex.** ✅ Done 2026-12-15: 19.9 s → 0.6 s on 16.5k files; cold index 19.8 s → 3.5 s (parallel). Story: S14.
   - Reindex is a full rebuild: 225 ms for this repo (fine), but **9 s for 10k files**. During that time, queries keep serving the old index, but every edit costs a full rebuild.
   - Fix: re-parse only the changed files (mtime/hash), and update symbols and edges for those files. Queries are already fast (search 0.4 ms, detail 0.7 ms p50), far under the 150 ms target.
8. **Snapshot extraction cost on the node.** ✅ Done with item 1 (only changed files are written). Story: S13.
   - On the big tree, the download is ~0.6 s but the job's sync step takes ~2.5–3.4 s. Most of that is unpacking 10k files and rewriting every one.
   - Fix: covered by item 1 (only write changed files). Until then, skip files whose size and mtime already match.

Things the numbers say **not** to prioritize yet:
- Job dispatch overhead on REST (~1 ms to start, ~6 ms end to end for `true` on a checkout node, ~76 ms with a small-repo snapshot).
- Index query latency.

Both are already negligible against build and test time.

## Adding a story

1. Add it to `stories.md` with its baseline, gittem steps, metrics and status.
2. If it is measurable, write a `story_*` function in `run.py`:
   - It returns `{"samples": {variant: [{"total": s, "cpu": s, "bytes": n, ...}]}, "notes": [...]}`.
   - Register it in `STORIES` and `main()`.
3. Keep the baseline honest: equivalent work, and the common process done well. When something can't be measured locally, state it as a caveat instead of modelling it silently.
