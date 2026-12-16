# gittem spec — Repo health

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 10. Repo hygiene

### 10.1 Enforced repo structure (E1)

`.gittem/structure.yaml` is enforced on push, on workspace writes and in review:

```yaml
limits:
  max_file_bytes: 200KB
  max_file_lines: 600
  max_function_lines: 80          # uses the semantic store
layout:
  - match: "src/**/*.rs"
    test_at: "src/**/tests/{name}_test.rs"
    require_test: true
  - match: "services/*/"
    require: ["README.md", ".ael/"]   # e.g. every service must have a spec
naming:
  files: snake_case
imports:
  - deny: "services/*/internal/** from services/*"
```

- Violations block the write with a machine-readable error, so agents can fix them themselves.
- `gm structure fix` repairs what it can automatically.
- Ratchet mode for existing repos: no new violations are allowed, and existing ones show as debt.

### 10.2 Docs native (E2)

- Docs are indexed and linked to code and specs in the graph, and agents get them in `context`.
- Generated out of the box:
  - API reference
  - module overviews
  - architecture maps from the graph
  - changelogs from intents
- Drift detection, with automatic updates by low-stakes agents.

---

### 10.3 Code quality analysis (E3)

Static checks for **duplicate code, complexity, dead code and structural decay** run out of the box, alongside the security pack ([§9.3](05-security.md#93-security-analysis-out-of-the-box-s2)). They are part of the deterministic review gates and the health ratchets ([§6.4](02-work-and-review.md#64-review-for-the-agent-era-b4)).

| Check | Default tools (adapters) | What gittem adds |
|---|---|---|
| **Duplicate code** | jscpd, PMD CPD | Clone detection on **normalized syntax trees** from the semantic store ([§5.1](01-code-intelligence.md#51-semantic-code-store-a1)), so renamed variables and reformatting don't hide copies. It runs **across the whole repo and across repos** in the org, not just within a diff. |
| **Complexity** | lizard, radon (Python), gocyclo and gocognit (Go), clippy `cognitive_complexity` (Rust), eslint `complexity` (TS/JS) | Cyclomatic and cognitive complexity, nesting depth, parameter count and function and file size, computed once per changed symbol and cached. |
| **Dead code** | vulture (Python), knip (TS/JS), `deadcode` and `staticcheck` (Go), cargo-machete and cargo-udeps (Rust) | Cross-checked with the knowledge graph ([§5.2](01-code-intelligence.md#52-code-knowledge-graph-a2)): unused exports, unreachable functions, unused dependencies, stale feature flags. |
| **Architecture** | (graph-native) | Dependency cycles, layer violations, coupling and cohesion per module, and "god" files and classes, all from the graph. |
| **Hotspots** | (graph + history) | Churn × complexity × bug history: the code that changes most, is hardest to understand and breaks most often. Hotspots are prioritized for refactoring. |
| **Test quality** | mutation testing (cargo-mutants, mutmut, Stryker, go-mutesting) on changed code, on demand or nightly | Catches tests that execute code without really checking it. This is especially important when agents write the tests. |

**Agent-aware checks:**

- **"This already exists."** When an agent writes a function that duplicates or nearly duplicates existing code, gittem flags it **live in the workspace** ([§7.1](03-agents-and-devices.md#71-clone-free-work-c1)), before commit, with a pointer to the existing helper: "`parse_order_id` in `orders/util.rs` does this". Agents reuse instead of re-implementing. Re-implementation is one of the most common ways agent-written codebases bloat.
- **Complexity budgets per change.** A change can't push a function past its limits, or add net complexity to a hotspot, without a waiver. Agents get the limit violation as a structured error and simplify on their own.
- **Refactoring agents.** Low-stakes standing orders ([§11.1](07-integrations.md#111-events-f1)) can work down duplication, dead code and hotspot debt continuously, as small, fully tested intents.

**Configuration.** Thresholds live in `.gittem/structure.yaml` ([§10.1](#101-enforced-repo-structure-e1)), with sensible defaults per language:

```yaml
quality:
  max_cyclomatic: 15
  max_cognitive: 20
  max_params: 6
  duplication:
    min_tokens: 80          # report clones at least this large
    scope: org              # repo | org
  dead_code: block_new      # block_new | warn | off
  ratchet: true             # no regression vs main for any metric
```

Results are unified `finding` records, the same as security findings, shown in review, inboxes, change feeds and the codebase health score.

