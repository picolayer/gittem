# Health: make the codebase better

These pages answer "is this codebase, and the context our agents work from, getting better or worse, and what should we clean up?".

![The Agent context page: a score for the instructions agents read, and what lowers it](../images/context-light.webp)

| Page | URL | Question it answers |
|---|---|---|
| [Agent context](#agent-context) | `/context` | Are our agent instructions lean, current, consistent and enforced? |
| [Coverage](#coverage) | `/coverage` | Do tests run our code, is that getting better, and what does my change leave untested? |
| [Dead code](#dead-code) | `/dead-code` | What can we delete? |
| [Comments](#comments) | `/comments` | Which comments need attention: TODOs, placeholders, commented-out code, suppressions? |

Agent context, Dead code and Comments are computed with the code index and served from memory. The old URLs `/rules` and `/code?tab=dead` still work.

## Agent context

**Question:** what do our coding agents read before every task, is it any good, and is it followed?

"Agent context" is every instruction file an agent loads: `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md` and `GEMINI.md` in any directory (nested ones apply to their directory), `.cursorrules` and `.cursor/rules/`, `.github/copilot-instructions.md` and `.github/instructions/`, `.windsurfrules`, `.windsurf/rules/` and `.devin/rules/`, `.clinerules`, `.continue/rules/`, `.junie/AGENTS.md` and `.junie/guidelines.md`, `.roo/rules*/` and `.roorules`, `CONVENTIONS.md`, Claude rules (`.claude/rules/`), commands (`.claude/commands/`) and skills (`.claude/skills/*/SKILL.md`). A rule limited to some paths (`paths:` in a Claude rule, `globs:` in a Cursor rule, `applyTo:` in a Copilot one) shows its paths, and counts as loaded for those files, not in every session. `@path` imports, symlinks and short "see AGENTS.md" stubs are followed. Agents covered: Claude, Codex, Cursor, Copilot, Gemini, Windsurf, Cline, Continue, Junie, Roo, Aider, opencode.

The page has eleven tabs.

### Quality

A score from 0 to 100, the weighted average of seven parts:

| Part | Weight | Measures |
|---|---|---|
| Size | 20 | Tokens of standing context for the agent that loads the most. Under 3k tokens is lean; 25k scores zero. |
| Freshness | 20 | Stale and out-of-step findings (below). |
| Enforced | 15 | Share of rules backed by a check. |
| Followed | 15 | Violations of enforced checks in the code right now. |
| Actionable | 10 | Vague rules such as "write clean code". |
| No repeats | 10 | Bytes of the same rule copied across files. |
| Coverage | 10 | Rules some agents don't get. |

The tab also shows each agent's size (every session, scoped folders, on demand), the repeated and vague rules, and the size over time. History is rebuilt from first-parent git history in the background, and the hub records a daily snapshot even when nobody opens the page (`~/.gittem/hub-context-history.json`).

Measured on a large production monorepo: score 58; Claude loads 10.1k tokens (39.5 KB) every session, with 566 KB of skills on demand; 0 of 666 rules enforced, 22 stale; instruction files grew from 1.8 KB (Sep 2025) to 829 KB in 71 files.

### Findings

Problems in the instructions, each with the lines it comes from:

| Finding | Means |
|---|---|
| Stale | A path that doesn't exist; a command whose package.json script, make target, just recipe or Python tool doesn't exist; a function name no file contains; a standing file unchanged for 120+ days while 200+ commits landed in what it covers. |
| Disagrees with the repo | A package manager with no lockfile in the repo; a Node, Python, Go or Rust version that contradicts `.nvmrc`, `.python-version`, `.tool-versions`, `engines`, `requires-python`, `go.mod` or `rust-toolchain`; files for the same folder that disagree on a version. |
| Too much context | An agent loading over 40 KB of standing instructions every session. |
| Not shared / No instructions | Rules some agents don't get, or an agent the team uses with no instructions at all. |
| Worded differently / Contradiction | The same rule worded differently in two files, or one file saying the opposite of another. |
| Duplicate, Pointer | A rule repeated across files; a file that only points to another. |

### Checks

The rules that are machine-checked, from `.gittem/checks.yaml`, with their latest result and every violation (`file:line`, excerpt). An agent can skip a sentence in `AGENTS.md`; it can't skip a check. The same engine runs in three places:
- `gm check` on the command line, as a git hook or in CI;
- this tab (`GET /api/checks`), rerun after each reindex;
- the MCP tool `check_changes`, which agents call before they say they are done.

The page also drafts a check for each prose rule that a machine can verify (package managers, file length, immutable paths, import boundaries, required files, files that must not be committed, forbidden code, license headers), as YAML to review and paste. A prose rule counts as enforced when a check's `source` names its file and line, or its `description` says the same thing. The file format is in the [checks reference](../reference/checks.md).

The **Not working** filter shows setup that fails without a word: a rule limited to paths no file has, a setting its agent ignores, an `AGENTS.md` that a `CLAUDE.md` hides from Claude Code, and commit hooks that don't run in this checkout, each with the fix. [`gm context check`](../reference/cli.md#gm-context) says the same, and exits 1 for CI.

### Coverage, Files, Unified rules

- **Coverage:** which agents get which rules and MCP servers. What each agent reads links to its documentation, with the day it was checked.
- **Files:** every instruction file, the agents that read it, its scope and its rules.
- **Unified rules:** every distinct rule across all files, where it comes from, which agents miss it, and which checks enforce it.

### MCP servers

The MCP servers configured per agent, from `.mcp.json` (Claude Code), `.cursor/mcp.json`, `.vscode/mcp.json` (Copilot), `.gemini/settings.json`, `opencode.json[c]`, `.codex/config.toml` and `.roo/mcp.json`, and which agents are missing a server others have. Environment and header values are never shown, only their names; secret-looking arguments and URL credentials are redacted.

**How to act:**
1. Fix stale findings first: they mislead every agent on every task.
2. Turn the most important prose rules into checks with the suggested YAML.
3. Cut repeated and vague rules to bring Size down.
4. Give every agent the same rules, for example by making `CLAUDE.md` import `AGENTS.md`.

**Agent and CLI:** MCP `agent_rules {agent?}` (unified rules, inconsistencies and enforced checks) and `check_changes {base?, all?}`. CLI `gm check`. API: `/api/rules`, `/api/mcp`, `/api/checks`, `/api/context-quality` ([reference](../reference/api.md#agent-rules-and-mcp-configs-apirules-apimcp)).

**Limits:** rules are found from bullet, numbered and short imperative lines outside code fences, and compared after normalizing wording. `command` checks run in [`gm verify`](../reference/cli.md#gm-verify), not in `gm check`.

### Docs

The architecture docs (`ARCHITECTURE.md`, `architecture/`, `docs/architecture/`, `adr/`, or the `docs:` globs in `.gittem/docs.yaml`) checked against the code: each file, command and name they mention that doesn't exist, and the services, apps and Lambdas no doc names. Agents check the docs their change touches with `architecture_docs` (`gm docs check`).

### Notes, Told, Toolchain

- **Notes:** the [notes](agents.md#notes) pinned to files, folders and symbols, whether each still holds (current, moved, needs a look, orphaned), and a form to add one. Notes agents propose are marked.
- **Told:** what the context hooks told each agent session, moment by moment (start, read, edit, test run, stop): each item and why it was sent, its size and how long the answer took. Click a session to see only it.
- **Toolchain:** the type checkers, linters, formatters and test runners the hub runs on agents' changes, where each was found, and the install command for a missing one (`gm tools`, `project_tools`).

## Coverage

**Question:** how much of our code do tests run, is that going up or down, and which lines of a change does no test run?

**What you see:**
- the latest full run's coverage and its change since the previous one;
- a trend of full runs over time;
- **Changes in progress:** every checkout with uncommitted or unpushed work, with a **Check** that runs the tests using the changed files under coverage and lists the changed lines none of them run;
- files with the most untested lines;
- every run, full or for a change.

**How it's measured:** with the project's own coverage tool (pytest-cov, cargo llvm-cov, vitest, coverlet; see [`gm tools`](../reference/cli.md#gm-tools)). Only code lines count, so changed blank lines and comments are never "untested".

**Keeping it current:** **Run the full suite** measures now. With `coverage: track` in `.gittem/project.yaml`, the hub runs the suite each time the default branch moves. Every `gm coverage` run, and every agent's `coverage` call, adds a point.

**Agent and CLI:** MCP `coverage`, `gm coverage [--affected] [--history]`. API: `GET /api/coverage`, `POST /api/coverage/run`, `GET /api/coverage/patch` ([reference](../reference/api.md#toolchain-diagnostics-and-coverage)).

**Limits:** a full run is as slow as your suite, and it needs whatever services the tests need. Affected-test runs only show lines that those tests could reach.

## Dead code

**Question:** what code does nothing use, so we can delete it?

**What you see:** functions, classes and methods with no reference anywhere (other files, further uses in their own file, configs, templates, project files), and source files nothing imports that aren't entry points. Each symbol has a confidence:
- **high:** private, or nothing could reach it by name;
- **medium:** public, so code outside the repo could still use it by name.

Skipped to avoid false positives: tests, decorated or attributed definitions, framework conventions (Next.js `app/` and `pages/` exports, `override`), generated code (`swagger`, `openapi`, `codegen`, `generated`), C# MVVM `On…Changed` hooks, `partial` members, and XAML markup extensions, converters and behaviors.

**How to act:** delete high-confidence items with a normal review. For medium ones, search for reflection, plugin registration or external callers first. Commented-out code is the other half of the same cleanup: see [Comments](#comments).

**Measured** on a large production monorepo: 462 symbols (9.9k lines) and 55 files (3.8k lines), from 257k symbols checked in 1.7 s. A `git grep` spot check of 14 sampled medium-confidence symbols found 13 referenced only in their own file.

**Agent and CLI:** MCP `dead_code {path?, kind?}`. API: `GET /api/deadcode` ([reference](../reference/api.md#dead-code-apideadcode)).

**Limits:** references are matched by name, so a symbol whose name is used elsewhere for something else is not reported: it errs toward keeping code. Code used only through reflection or from outside the repo can still show up.

## Comments

**Question:** which comments need attention?

**What you see:** comment density, doc coverage of public code, and tabs:

| Tab | Shows |
|---|---|
| TODO / FIXME | TODO, FIXME, HACK, XXX and BUG markers, with owner and issue reference |
| Placeholders | text left in place of code, such as "... rest of the code unchanged" or "implement later" |
| Commented-out code | blocks of code in comments |
| Suppressions | lint and type-check suppressions by kind and rule: eslint-disable, noqa, type: ignore, ts-ignore, `#[allow]`, `#pragma warning disable`, nolint, ... |
| Outdated names | comments that name functions no longer in the code |
| Undocumented | the most used public code without a doc comment |
| By folder | totals per folder |

Test files are left out unless you include them.

**How to act:** placeholders are usually an agent's unfinished edit; fix them first. Commented-out code can go: git keeps the history.

**Agent and CLI:** MCP `comments {kind?, path?, tests?}`; agents can call it to check they left no placeholder. API: `GET /api/comments` ([reference](../reference/api.md#comments-apicomments)).
