# Context benchmark: B1–B6 without an agent

gittem against eight code-context tools on the benchmarks of [spec §20.5](../../docs/spec/14-context-engine.md#205-benchmarks) that need no agent. Round 1 ran all arms in December 2026. Round 2 ran gittem again after the changes round 1 called for ([below](#round-2-gittem-after-round-1)). Round 3 ran every arm on 17 larger repositories in Python, Go, Rust, TS/JS and C# ([below](#round-3-large-repositories)).

- **Arms:** gittem, [sgx](https://github.com/TimMikeladze/sgx), [codegraph](https://github.com/colbymchenry/codegraph), [codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp) (CBM), [Graphify](https://github.com/Graphify-Labs/graphify), [GitNexus](https://github.com/abhigyanpatwari/GitNexus), [repowise](https://github.com/repowise-dev/repowise), [gortex](https://github.com/zzet/gortex) and [Serena](https://github.com/oraios/serena), each built from source at the commit in [`harness/clone-tools.sh`](harness/clone-tools.sh), plus **plain**: grep and the file tree.
- **Repositories:** pytest d5cef25fd01b, caddy 23ef0d17ecbf, django 7045038d1c88.
- **Where:** a Linux VM (6 CPUs, 12 GiB), with no route to the host machine. Each arm had its own home folder and caches, no API keys, and telemetry off. Steps that need an LLM key weren't run: repowise's prose and `ask`, Graphify's LLM backends, and sgx's `ask` and `distill`. sgx ran without vectors, because its default install skips onnxruntime.
- **Wired:** every arm answered a symbol lookup and a free-text query on all three repositories before its runs counted.

## Round 1 results

`python3 harness/summarize.py results` prints every table, with round 2's gittem rows in place of round 1's. In short, round 1:

| | Measured | gittem | Best other arm |
|---|---|---|---|
| B1 | Full index of django | 0.84 s, 166 MiB peak, 8.9 MiB on disk | sgx and CBM about 13 s, 575–720 MiB |
| B1 | Saved file to fresh answer | 1.05 s, by watcher | gortex 0.53 s, by watcher; the others need a command, 1.7–69 s |
| B6 | Hook time, p50 | 9 ms (Stop only) | CBM 19–36 ms, adding 0.3–1.1 KB of context |
| B3 | Files for an issue, recall@10 (30 SWE-bench Verified tasks) | 0.00 from the issue text; 0.35 with one lookup per identifier | codegraph 0.62, Graphify 0.60, sgx 0.57 |
| B2 | Go callers against gopls, precision / recall (caddy) | 0.24 / 1.00 | Serena, through gopls, 0.94 / 0.84 |
| B4 | Tests for a commit, recall (pytest, 20 commits) | 1.00, but all 106 test files on 14 of 20 commits | codegraph 1.00 with 77 files |
| B5 | Notes that survive six months of django history | not built yet | sgx 17/20; 2 comment-only edits flagged as changes, 1 deleted symbol followed to a namesake |

B1 compares time until a tool can answer, not equal work: gittem indexes code files only, and other tools do more per file.

## What round 1 changed for gittem

1. **Search from an issue's text.** `search_symbols` takes names, so issue text finds nothing. Ranked full-text search over names, docstrings and paths, kept in the hub, should reach the 0.55–0.62 of the best arms. gittem already catches up after a checkout in 0.5 s, against 10–220 s for the others.
2. **Precise Go references.** Go answers are name matches (methods 80 right of 377). Run gopls in the hub, as tsserver, ty and rust-analyzer run today, and say when an answer is a name match.
3. **Tests through conftest.** A changed `testing/conftest.py` selects its whole folder, which is the whole suite, while `full_suite` stays empty. Select through the fixtures that reach the change, and say when the selection is the whole suite.
4. **Context hooks.** gittem has a Stop hook only. Hooks for session start, prompt and tool use, answered by the hub, can stay under 50 ms at p95; hooks written in Node cost 0.5–0.9 s.
5. **Freshness and notes.** Most of gittem's 1.05 s freshness is its 800 ms quiet period before reindexing; 150–200 ms would match gortex. Anchor notes on a hash of the normalized syntax tree, so comment-only edits don't count as changes and moved code is followed by its body, not its name.

## Round 2: gittem after round 1

Round 2 ran only the gittem arm, on the same VM, repositories, tasks and commits, with the same scoring. The other arms' rows are round 1's; their tools didn't change. Round 1's gittem rows are in [`results/round1-gittem/`](results/round1-gittem).

| | Measured | gittem, round 1 | gittem, round 2 | Best other arm |
|---|---|---|---|---|
| B3 | Files for an issue: recall@5 / recall@10 / MRR (30 tasks) | 0.00 / 0.00 / 0.00 | **0.73 / 0.83 / 0.74** | codegraph 0.55 / 0.62 / 0.41 |
| B2 | Go callers against gopls: precision / recall (caddy) | 0.24 / 1.00 | **0.92 / 1.00** | Serena 0.94 / 0.84 |
| B4 | Tests for a commit: recall, median files, commits on all 106 | 1.00, 106, 14 of 20 | **1.00, 28, 5 of 20** | codegraph 1.00, 77, 0 of 20 |
| B1 | Saved file to fresh answer (pytest, caddy, django) | 1.05 s, 0.93 s, 1.05 s | **0.36 s, 0.50 s, 0.43 s** | gortex 0.34 s (pytest), 0.53 s (django) |

What changed:

1. **`explore`** ([MCP](../../docs/reference/mcp.md#explore), `gm explore`): BM25F over each file's path, defined names, declarations and text; exact boosts for paths (traceback lines too), dotted modules, `Class.method` and rare identifiers; the best single symbol; a short random walk over the dependency graph; tests ranked after code. No model and no embeddings. It was tuned on 99 other SWE-bench Verified tasks from django, pytest, sphinx, requests, xarray, sympy and pylint, none of them among the 30 sealed tasks: recall@10 0.83 and MRR 0.62 there. The sealed tasks ran once, after tuning ended. On django, the first question takes 0.3 s and later ones 50–90 ms through MCP. `gittem+ids`, round 1's lookup by identifier, is kept as a control and scores 0.35 again.
2. **gopls** joins tsserver, ty and rust-analyzer in the hub, found on `PATH`, in `GOBIN` or in `GOPATH/bin`. Answers that are name matches now say so. The one imprecise case is `IsUnixNetwork`, which caddy defines both as a function and as a method in the same file; the benchmark asks for both.
3. **Tests through `conftest.py` and by symbol.** A conftest stands for the tests that use the fixtures the change reaches; only a hook, an autouse fixture or module-level code makes it stand for its folder. Past the first file, the change travels only through the functions and classes that contain a use. Test files that mention a distinctive changed string (an option, a key) are selected. A selection that covers every file in pytest's `testpaths` is reported as the whole suite: the 5 commits that select all 106 files say so. On 40 older pytest commits used for tuning, files per commit fell from 95 to 67 on average, and recall from 0.94 to 0.92. Two commits miss tests that check pytest's output through a subprocess instead of calling the changed code.
4. **Freshness.** The hub reindexes 150 ms after a save of up to three file events, instead of 800 ms, and keeps 800 ms for larger bursts such as a checkout.

The full index of django took 1.5 s in this run, the first `gm` run after the VM booted. Repeated outside the harness, it took 0.63–0.71 s, against 0.69–0.82 s for round 1's build.

Still to do from round 1: context hooks (X6), notes that survive history (B5), and freshness and coverage stated on every answer (X9). All three were built after round 2; B5 is below.

## B5: gittem's notes through six months of django

gittem's notes ([`gm notes`](../../docs/guide/agents.md#notes)) ran on round 1's B5 task: 20 notes on django functions and classes at 13107fa2, checked at 7045038d, picked and judged by round 1's rules (seed 20261217; 5 unchanged, 2 with text-only changes, 5 with body changes, 4 moved, 4 deleted). [`harness/b5_gittem.py`](harness/b5_gittem.py) seeds the notes with `gm notes add` and checks them with `gm notes check`; it ran on the host, since B5 measures answers, not time. Rows are in [`results/b5_gittem.jsonl`](results/b5_gittem.jsonl). Note anchoring was tuned beforehand on other windows only: django 922c4cf9..13107fa2 and pytest 6bec8802..dbf7dee8, seed 7 (106 notes). The sealed window ran once, after tuning ended.

| Arm | Right, by round 1's rule | Correct as judged | Wrong |
|---|---|---|---|
| gittem, default | 16/20 | 14 | 3 body changes inside classes not flagged: a note on a class watches its public surface, by design. 1 deleted function followed to a namesake with the same body in a test file |
| gittem, `--watch body` | 19/20 | 17 | the same deleted function |
| sgx (round 1) | 17/20 | 13 | 2 comment-only edits flagged as changes, 1 deleted symbol followed to a namesake |

Round 1's rule counts a moved note that's flagged for a person, but not followed, as right; "correct as judged" counts only answers that need no person (2 of gittem's and 4 of sgx's are flagged moves). gittem ignored both text-only edits.

## Round 3: large repositories

Round 3 ran every arm on 17 more public repositories, from 260 to 21,300 code files, in the same VM (6 CPUs, 12 GiB, 77 GB disk, no route to the host) and with the same tool builds as round 1. gittem was built once, at the start, from a snapshot of the working tree (snapshot hash `687688cb3257c5e7`, in every gittem row's `arm_version`). It wasn't rebuilt during the round, and nothing in it was tuned on these tasks. The round took about 16 hours of wall time: B3 3 h 40 min, B1 9 h 20 min, B2 15 min and B4 2 h 50 min, including reruns.

`python3 harness/summarize_r3.py results/r3 data/r3` prints every table, including per-repository ones; [`results/r3/summary.md`](results/r3/summary.md) is its output.

### Repositories, tasks and limits

[`data/r3/repos.json`](data/r3/repos.json) pins each commit and names the definition B1 edits and the symbol it looks up.

| Language | B3 and B1 (pinned at the newest task's base commit) | B1 only (default branch, 18 December 2026, shallow clone) |
|---|---|---|
| Python | scikit-learn, matplotlib, astropy | home-assistant/core (21,263 .py files) |
| Go | prometheus, hugo, terraform | kubernetes (18,384 .go) |
| Rust | ruff, tokio, nushell | – |
| TS/JS | babel, vuejs/core, docusaurus, preact | vscode (16,316 .ts/.js) |
| C# | – | roslyn (18,257 .cs) |

- **B3 tasks** ([`data/r3/b3_tasks.json`](data/r3/b3_tasks.json), sha256 `bdb82c9ea89bdc71f0ab2b2e8706dd7c6470864abed7562d6b5b07d4044b8d9c`), written before any arm ran by [`harness/b3_prep_r3.py`](harness/b3_prep_r3.py). Python tasks come from SWE-bench Verified repositories that weren't used to tune gittem. The rest come from SWE-bench Multilingual, from its Go, Rust and TS/JS repositories with the most tasks. A task counts if its gold patch changes a non-test code file. Per repository, eligible tasks are sorted by the sha256 of the instance id and the first 10 are taken, or all of them when there are fewer: 95 tasks. In that order, positions 0, 2, 4, … form the **sealed** half (51 tasks) and positions 1, 3, 5, … the **dev** half (44). The sealed half is every arm's headline. The dev half is for tuning gittem later; this round only gittem and plain ran it.
- **B2** adds prometheus and hugo: 30 functions each, sampled by round 1's rule (seed 20261217), with callers from gopls v0.22.0 `call_hierarchy`, written before any arm ran: [`b2_prometheus_truth.json`](data/r3/b2_prometheus_truth.json) (sha256 `c7de14e2…`) and [`b2_hugo_truth.json`](data/r3/b2_hugo_truth.json) (`26182fc2…`).
- **B4** adds scikit-learn and astropy: the 20 newest non-merge commits before the pinned commit that change 1–5 library files and a test file (round 1's rule), written before any arm ran: [`b4_scikit-learn_commits.json`](data/r3/b4_scikit-learn_commits.json) (`28728c5b…`) and [`b4_astropy_commits.json`](data/r3/b4_astropy_commits.json) (`dae597b4…`). Tests are `test_*.py` under a `tests/` folder (`LAYOUT` in `b4.py`). Rounds 1 and 2 still run unchanged without `CTX_ROUND`.
- **Language servers in the VM:** gopls v0.22.0 (B2's truth, Serena, gittem), rust-analyzer (rustc 1.100.1) and tsserver. There was no pyright outside Serena's own, no ty, no typescript-language-server and no .NET, so nothing served C#.
- **Limits:** B3 gave each repository's first index 30 minutes and each later task 10 minutes. B1 gave each full index 30 minutes, and 20 minutes on the four B1-only repositories. Timeouts, crashes and out-of-memory kills are results: they score 0 in B3 and are shown in B1. B3 ran two arms at a time, so its update times are indicative only. B1 ran one arm at a time with nothing else running. B2 and B4 ran one arm at a time, except GitNexus's B2 rerun on prometheus, which overlapped B4 (neither records times). From 13:28 to 13:43 EST, a build on the host shared the VM's CPU. Only B4 on astropy ran then, and B4 records no times.

### B3: files for an issue (sealed half, 51 tasks)

Each language cell is recall@10 / MRR, with the task count in brackets.

| Arm | Python | Go | Rust | TS/JS | All: recall@5 | All: recall@10 | All: MRR | errors / timeouts |
|---|---|---|---|---|---|---|---|---|
| plain | 0.27 / 0.06 (15) | 0.13 / 0.07 (10) | 0.17 / 0.11 (12) | 0.07 / 0.02 (14) | 0.06 | 0.16 | 0.06 | 0 / 0 |
| gittem | 1.00 / 0.69 (15) | 0.70 / 0.47 (10) | 0.75 / 0.53 (12) | 0.43 / 0.29 (14) | 0.66 | 0.73 | 0.50 | 0 / 0 |
| gittem+ids | 0.33 / 0.22 (15) | 0.03 / 0.12 (10) | 0.25 / 0.13 (12) | 0.14 / 0.08 (14) | 0.20 | 0.20 | 0.14 | 0 / 0 |
| sgx | 0.67 / 0.50 (15) | 0.17 / 0.16 (10) | 0.33 / 0.18 (12) | 0.36 / 0.06 (14) | 0.30 | 0.41 | 0.24 | 0 / 0 |
| codegraph | 0.73 / 0.41 (15) | 0.33 / 0.31 (10) | 0.33 / 0.20 (12) | 0.14 / 0.11 (14) | 0.34 | 0.40 | 0.26 | 0 / 0 |
| cbm | 0.73 / 0.33 (15) | 0.37 / 0.22 (10) | 0.75 / 0.42 (12) | 0.32 / 0.15 (14) | 0.45 | 0.55 | 0.28 | 0 / 0 |
| graphify | 0.60 / 0.28 (15) | 0.73 / 0.20 (10) | 0.29 / 0.11 (12) | 0.30 / 0.17 (14) | 0.28 | 0.47 | 0.19 | 0 / 0 |
| gitnexus | 0.40 / 0.07 (15) | 0.40 / 0.11 (10) | 0.25 / 0.07 (12) | 0.23 / 0.12 (14) | 0.18 | 0.32 | 0.09 | 0 / 0 |
| repowise | 0.60 / 0.49 (15) | 0.17 / 0.07 (10) | 0.38 / 0.09 (12) | 0.29 / 0.13 (14) | 0.23 | 0.38 | 0.22 | 0 / 0 |
| gortex | 0.53 / 0.41 (15) | 0.00 / 0.00 (10) | 0.00 / 0.00 (12) | 0.00 / 0.00 (14) | 0.16 | 0.16 | 0.12 | 0 / 0 |
| gortex+explore | 0.67 / 0.44 (15) | 0.43 / 0.21 (10) | 0.38 / 0.42 (12) | 0.14 / 0.03 (14) | 0.33 | 0.41 | 0.28 | 0 / 0 |
| serena | 0.40 / 0.15 (15) | 0.03 / 0.11 (10) | 0.12 / 0.07 (12) | 0.07 / 0.04 (14) | 0.12 | 0.17 | 0.09 | 2 / 2 |

- **Dev half** (44 tasks): gittem recall@10 0.79 and MRR 0.62; plain 0.34 and 0.13.
- **Who leads where:** gittem leads in Python (1.00), Rust (0.75, tied with CBM) and TS/JS (0.43, against sgx's 0.36). Graphify leads in Go (0.73 against gittem's 0.70).
- **Where another arm beats gittem:** on 8 of 51 tasks another arm puts a gold file in its top 10 and gittem doesn't: 2 hugo, 2 nushell, 2 vuejs/core and 2 preact. gittem has a gold file first on 19 tasks and none in its top 10 on 13.
- **What fills gittem's top 10 on the 15 tasks it doesn't fully answer** (150 slots):
  - 13 hold demo, benchmark, website, example or script files (`demo/`, `benches/`, `website/`, `packages-private/`);
  - 10 hold tests or test helpers (`hugolib/integrationtest_builder.go` and `testhelpers_test.go` on both hugo tasks);
  - 10 hold `.d.ts` declarations.
- **Issue templates:** nushell's bug template asks for `version` output, and `crates/nu-cmd-lang/src/core_commands/version.rs` ranks first on 2 of its 3 sealed tasks. The gold files are named after the command the issue quotes (`ls -f` → `filesystem/ls.rs`, `split column` → `strings/split/column.rs`).
- **gortex:** `gortex` (symbol search with the issue text) returned nothing on 42 of 51 tasks, including every non-Python one. `gortex+explore`, its task-level command, is the row to compare.
- **Serena:** 2 of 3 babel tasks hit the 10-minute limit while looking up names through tsserver across 17,800 files.
- **codegraph:** its first pass had no index and returned nothing, because round 1 had built every index in B1 first. The harness now builds an arm's index before its first task when none exists, and codegraph ran again. Its empty rows are kept in [`results/r3/b3_codegraph_noindex.jsonl`](results/r3/b3_codegraph_noindex.jsonl).
- **Median update after a checkout** (two arms at once): gittem 0.35 s (hub restart), gortex 0.56 s, CBM 5.6 s, Serena 6.6 s, sgx 6.7 s, codegraph 8.4 s, Graphify 13 s, GitNexus 79 s, repowise 85 s.
- **Median query time:** gittem 0.13 s, sgx 0.41 s, codegraph 0.60 s, gortex 0.62 s, CBM 1.1 s, GitNexus 1.2 s, Graphify 2.2 s, repowise 2.3 s, Serena 10.4 s.

### B1: full index, memory, freshness

The first three columns summarize the 13 B3 repositories. Freshness is the time from saving an edited definition to an answer that has it. For gittem, the figure in brackets is a second probe made after the hub had finished starting. Index times on the four B1-only repositories follow.

| Arm | Index, median (s) | Peak memory, max (MiB) | Freshness, median (s) | kubernetes index (s) | vscode index (s) | home-assistant index (s) | roslyn index (s) |
|---|---|---|---|---|---|---|---|
| plain | 0.0 | 4 | 0.02 | 0.0 | 0.0 | 0.0 | 0.0 |
| gittem | 0.3 | 135 | 0.57, not reflected on 5 of 13 (0.32, 11 repos) | 3.5 | 8.6 | 4.6 | 10.0 |
| sgx | 5.7 | 2645 | 1.19 | 250.2 | 210.2 | 173.2 | 437.9 |
| codegraph | 7.8 | 2420 | 2.00 | 143.2 | 516.0 | 160.3 | 482.9 |
| cbm | 5.1 | 1990 | 6.09 | 103.5 | 182.9 | 70.2 | 179.6 |
| graphify | 12.8 | 814 | 12.36 | 898.8 | 468.8 | 405.5 | 421.4 |
| gitnexus | 90.5 | 3400 | 37.28 | failed | timeout | failed | failed |
| repowise | 94.7 | 1085 | 38.65 | timeout | timeout | timeout | timeout |
| gortex | 23.9 | 2700 | 0.45 | timeout | timeout | timeout | timeout |
| serena | 17.2 | 1800 | 6.82 | timeout | 29.1 | 399.1 | failed |

- **gittem's first freshness probe** was never reflected on 6 of 17 repositories: scikit-learn, astropy, terraform, tokio, prometheus and vscode. The cause is a startup race in the hub, fixed after this round and not part of this build. The hub now loads every project it has seen, 16 here. While it was still loading the others, an edit to a project whose watcher wasn't set up yet raised no event, and a startup build could also finish after a newer watcher build and overwrite it. The rows are reported as measured.
- **gittem's settled probe** took 0.21–1.85 s everywhere except vscode. There, the hub log shows the edited file reindexed in 1.1–1.7 s, but a `search_symbols` lookup of the renamed function didn't return it within 120 s. scikit-learn and matplotlib have no settled probe, because they ran before it was added.
- **Large repositories, peak memory / index on disk:**
  - gittem 0.7–1.3 GiB / 50–88 MiB;
  - CBM 2.3–3.6 GiB / 1.9–2.9 GiB;
  - sgx 4.3–7.6 GiB / 1.3–1.8 GiB;
  - codegraph 4.6–9.2 GiB / 1.2–2.5 GiB;
  - Graphify 5.1–7.1 GiB / 0.7–2.3 GiB.
- **Large repositories, freshness:** gittem 1.6–2.1 s at the first probe (1.0–1.9 s settled), except vscode; sgx 4.7–86 s; codegraph 48–82 s; CBM 71–185 s; Serena 104 s on home-assistant, and never reflected on vscode.
- **What failed on the large repositories:**
  - GitNexus ran out of Node heap on kubernetes, home-assistant and roslyn after 755–981 s, and timed out on vscode.
  - repowise and gortex timed out on all four.
  - Serena timed out on kubernetes and couldn't start on roslyn (no .NET).
  - Graphify built an index on all four, but its lookup of the known symbol failed and its freshness probe was never reflected.
- **Failed lookups of the known symbol** on B3 repositories:
  - gittem, `createApp` on vuejs/core: an exported `const` arrow function and a function nested in a `return`;
  - sgx, `Checker` on ruff: a `pub(crate) struct`;
  - sgx, `Component` on preact: an export alias of `BaseComponent`, so this one says little.

  On the B1-only repositories, codegraph also missed `HomeAssistant` and sgx missed `Kubelet`.

### B2: Go callers against gopls

Precision / recall at the level of (file, calling function), over 30 functions per repository.

| Arm | prometheus: precision / recall | hugo: precision / recall | errors |
|---|---|---|---|
| plain | 0.09 / 0.98 | 0.04 / 0.95 | 0 |
| gittem | 1.00 / 0.93 | 1.00 / 1.00 | 0 |
| sgx | 1.00 / 0.12 | 1.00 / 0.28 | 0 |
| codegraph | 0.82 / 0.93 | 0.89 / 0.69 | 0 |
| cbm | 0.94 / 0.92 | 0.91 / 0.66 | 0 |
| graphify | 0.19 / 0.98 | 0.16 / 0.92 | 0 |
| gitnexus | 1.00 / 0.76 | 0.88 / 0.59 | 0 |
| repowise | 0.96 / 0.79 | 0.81 / 0.69 | 0 |
| gortex | 1.00 / 0.99 | 0.30 / 0.95 | 0 |
| serena | 0.81 / 0.78 | 0.95 / 0.93 | 3 |

- GitNexus's first prometheus pass returned nothing. B1 on hugo had cleared its home registry, and `analyze` skips a repository whose `.gitnexus` is current without registering it again. B2 now starts GitNexus clean outside caddy, and it ran again; the empty rows are kept in [`results/r3/b2_gitnexus_unregistered.jsonl`](results/r3/b2_gitnexus_unregistered.jsonl).
- Serena errors (3): `Unmarshal`, `MarshalToSizedBuffer` and `IsZero` each matched several symbols, and Serena refused to choose.
- gittem's prometheus misses: all 6 are callers inside generated protobuf files (`prompb/*.pb.go`), of two functions defined in those files.

### B4: tests for a commit

Per repository: mean recall, commits with every changed test found, median test files selected, and commits where the answer was the whole suite (said, or every file selected). scikit-learn has 230 test files, astropy 342.

| Arm | scikit-learn: recall | all found | files | whole suite | astropy: recall | all found | files | whole suite |
|---|---|---|---|---|---|---|---|---|
| plain | 0.17 | 3/20 | 2 | 0/20 | 0.40 | 7/20 | 2 | 0/20 |
| gittem | 0.60 | 11/20 | 34 | 6/20 | 1.00 | 20/20 | 222 | 5/20 |
| sgx | 0.10 | 1/20 | 4 | 0/20 | 0.15 | 3/20 | 0 | 0/20 |
| codegraph | 0.30 | 5/20 | 153 | 0/20 | 1.00 | 20/20 | 283 | 0/20 |
| cbm | 1.00 | 20/20 | 230 | 20/20 | 1.00 | 20/20 | 341 | 20/20 |
| repowise | 0.38 | 7/20 | 0 | 19/20 | 1.00 | 20/20 | 341 | 19/20 |
| gortex | 0.07 | 1/20 | 0 | 0/20 | 0.88 | 17/20 | 8 | 0/20 |

- **gittem on scikit-learn:** all 9 commits it doesn't fully cover miss `sklearn/tests/test_public_functions.py` ([why](#b4-again-25-december-2026)). On astropy, gittem found every changed test, with a median of 222 of 342 files; 5 commits selected the whole suite.
- **CBM** answered "run all" on every commit (`GRAPH_REJECTED, INVENTORY_UNKNOWN, SELECTION_UNAVAILABLE`), which counts as the whole suite.
- **repowise** said "all tests" without naming a file on 19 of 20 scikit-learn commits. That counts as the whole suite, but recall counts only the files it named.
- **astropy rerun:** the first astropy pass lost every path from sgx, codegraph, CBM, repowise and gortex. The harness stripped a leading folder named after the repository, and astropy's package folder is `astropy/`. It now strips that folder only when the path doesn't exist as written but does without it. Those five arms ran again; plain and gittem don't go through that step. The first-pass rows are kept in [`results/r3/b4_astropy_prefix_bug.jsonl`](results/r3/b4_astropy_prefix_bug.jsonl).

### B4 again, 25 December 2026

gittem alone, built from b7eafc3, on the same commits with the same scoring. It ran on a Mac instead of the VM, which doesn't matter here: B4 measures no times. The new rows are in `b4.jsonl`; the ones they replaced are in [`results/b4_gittem_round2.jsonl`](results/b4_gittem_round2.jsonl) and [`results/r3/b4_gittem_round3.jsonl`](results/r3/b4_gittem_round3.jsonl). The tables above still show rounds 2 and 3.

| Repository | | recall | all found | files | whole suite |
|---|---|---|---|---|---|
| pytest (106 test files) | round 2 | 1.00 | 20/20 | 28 | 5/20 |
| | now | 1.00 | 20/20 | 19 | 4/20 |
| astropy (342) | round 3 | 1.00 | 20/20 | 222 | 5/20 |
| | now | 1.00 | 20/20 | 86 | 5/20 |
| scikit-learn (230) | round 3 | 0.60 | 11/20 | 34 | 6/20 |
| | now | 0.40 | 7/20 | 42 | 3/20 |

**scikit-learn's recall is lower because gittem selects the whole suite less often.** All 13 commits it doesn't fully cover miss one file, `sklearn/tests/test_public_functions.py`. That file is a list of function names, checked through `importlib`. 16 of the 20 commits add the function they change to the list, and the list doesn't name it before that commit. The benchmark hides changes to tests, so at that point nothing links the file to the change, and a tool that selects it does so by selecting broadly. Round 3 selected the whole suite on 5 commits where gittem now selects 12 to 127 files. Every other test these commits changed is selected.

### Files of round 3

- [`harness/b3_prep_r3.py`](harness/b3_prep_r3.py) picks the B3 tasks.
- [`harness/summarize_r3.py`](harness/summarize_r3.py) prints the tables.
- `CTX_ROUND=r3` points the other scripts at `data/r3` and `results/r3`.
- [`data/r3/`](data/r3) holds the repositories, the B3 tasks, the B2 truth and the B4 commits.
- [`results/r3/`](results/r3) holds one JSONL file per benchmark, plus the summary.

## Files

- [`harness/`](harness): one script per benchmark (`b1.py`–`b6.py`), the arms (`arms.py`), the VM's network lock (`vm-secure.sh`), and `summarize.py`.
- [`data/`](data): the B2 callers from gopls, the 30 B3 tasks, and the 20 B4 commits.
- [`results/`](results): one JSONL file per benchmark, with round 2's gittem rows, and B4's from 25 December. `round1-gittem/` holds the gittem rows they replaced. `b3_replaced.jsonl` and `b3_gortex_pytest_untracked.jsonl` hold rows that were run again, kept for the record.
