# Speed plan: less waiting, fewer tokens

The next phase is making gittem measurably faster for people and agents. Each item says what it removes, how we'll measure it, and the evidence. We measure before and after on a copy of a large production monorepo (about 22,000 files), with the perf suite.

## Done

| What | Before | After |
|---|---|---|
| **Parse cache on disk**, keyed by file content (`parse_cache.rs`). Tree-sitter results survive restarts and are shared by all worktrees of a repo | Monorepo cold index 6.2 s (CLI); 9–11 s in the hub | 1.6 s (CLI); 5.7 s in the hub at load average 14, with all 22,497 files from the cache |
| **Parse cache from a teammate** on a new machine | 10.8 s | 2.1 s (62 MB pack fetched in 212 ms) |
| **`gm cache run`**: build outputs shared across checkouts and teammates | `cargo build --release`: 80 s | 0.17 s on the second checkout (identical binary) |
| **Code from syntax trees**: `read_symbol`, `find_references`, `ast_search`, `repo_map`; signatures and doc lines in the index | Show a function: 133,878 tokens, 14 calls (grep, then read the file; 7 questions) | 3,831 tokens, 7 calls (97% fewer) |
| | Who calls it: 31,245 tokens, 85 calls (5 questions) | 3,926 tokens, 5 calls (87% fewer) |
| | Find code by shape: 177,783 tokens (4 questions) | 6,851 tokens (96% fewer); 50–150 ms a search |

## Next, in order

1. **Agents actually choosing these tools.** The numbers above are per question. Next, measure whole tasks: tokens and time for an agent fixing real issues with and without gittem's MCP, and tune tool descriptions until agents pick them over grep.

2. **Structural rewrite.** `ast_search` with a `rewrite` (ast-grep replacement) that previews a diff across the repo, for renames and API migrations in one call.

3. **Test results cached by input hash.**
   - *Change:* `gm test` keys each test target by the files the index says it depends on, plus the lockfile and toolchain. A target that passed with identical inputs is skipped, with its passing run named, including a teammate's run.
   - *Measure:* wall time of `gm test --affected` on the second run and on a teammate's machine.

4. **A pre-warmed worktree pool.**
   - *Change:* keep N worktrees per repo with dependencies installed and the index built, handed to a new agent at once. Refill them after the base moves.
   - *Measure:* time from "new agent" to the first useful tool call.

5. **Package downloads shared** (npm, PyPI, NuGet, crates). Pull-through mirrors on the hub, with blobs in the shared cache. They are content-addressed upstream, so they are safe from any teammate.
   - *Measure:* a fresh clone's `pnpm install` / `uv sync` on a second machine.

6. **Warm build daemons per worktree.** Keep `tsc --watch`, `cargo check` and dotnet build servers running for active worktrees, so an agent's "does it compile" is incremental.
   - *Measure:* time from edit to type-check answer.

7. **Derived results on disk.** Dead code, comments, rules and conflict diffs are recomputed after every restart today. Key them by the tree hash (the parse cache's idea, one level up) so the GUI is ready the moment the hub starts.
   - *Measure:* time from hub start to every Home card being filled (about 60 s today on that monorepo).

8. **One test run serves many agents.** When several agents ask for the same suite at the same commit, run it once and give everyone the result (job dedup).
   - *Measure:* CPU-minutes per hour with 5 agents active.

9. **Line-level conflicts between teammates.** Share changed line ranges, not just paths, so cross-person warnings are as precise as in-hub ones. See [team-stories.md](team-stories.md).

## Evidence notes

- **Structural code tools:**
  - Codebase-Memory (arXiv 2603.27277) reports −99% tokens on structural queries, but 83% vs 92% answer quality.
  - Vendor claims of 5–34× fewer tokens measure bytes, not model tokens.
  - We will report our own numbers.
- **Test selection:** Meta's predictive test selection (arXiv 1810.05286) caught more than 99.9% of faulty changes running about a third of the tests.
- **Cache poisoning is real:** Nx CVE-2025-36852. That is why build entries are signed and need trust, while blobs only need a hash check.
