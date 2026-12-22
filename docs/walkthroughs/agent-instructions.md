# Keep agent instructions true

Instruction files drift. A path moves and `AGENTS.md` still names it, one file says "rebase" and another "never rebase", a new agent arrives and reads none of them, and a rule nobody checks gets skipped. This walkthrough finds those problems, turns the rules that matter into checks, adds notes for what the code can't say, and shows what agents were actually told. It's for whoever owns a repository's agent setup, and for agents asked to tidy it.

## Scenario

You maintain gittem's own repository, which several kinds of agent work in. It has an `AGENTS.md`, a `CLAUDE.md` that imports it, and a `GEMINI.md` for the Gemini extension in `plugins/gemini/`. `.gittem/checks.yaml` already enforces a set of checks. You want to know which agent reads what, whether any of it is wrong, which rules are only prose, and what agents were told while they worked. The output below is this repository's, from when the page was written; the counts change as the files do.

## What you need first

- A hub with the repository added and an agent connected: [Getting started](../guide/getting-started.md).
- The context hooks for the "what agents were told" part: `gm context install claude` (or `codex`, `gemini`), as in [Context engine, hooks and notes](../guide/context.md).
- [Agents → Agent context](../guide/health.md#agent-context) explains each tab this walkthrough visits.

## Steps

### 1. See which agent reads which file

Agent (MCP [`agent_rules`](../reference/mcp.md#agent_rules)):

```json
{}
```

A person runs the same with `gm tool agent_rules`:

```json
{"summary": {"files": 3, "rules": 18, "rules_by_scope": {"": 9, "plugins/gemini": 9},
             "rules_missing_for": {}, "inconsistencies": 0, "enforced_checks": 11, …},
 "files": [{"path": "AGENTS.md", "agents": ["codex", "cursor", "copilot", "windsurf", "roo", "opencode"], "rules": 9},
           {"path": "CLAUDE.md", "agents": ["claude"], "rules": 0},
           {"path": "plugins/gemini/GEMINI.md", "agents": ["gemini"], "rules": 9}],
 "rules": [{"rule": "**Commit messages follow [Conventional Commits](…)…", "scope": "",
            "from": ["AGENTS.md:5"], "missing_for": [], "enforced_by": []}, …],
 "rules_page": "16 of 18 rules shown (from 0); pass offset=16 for the next ones, or a larger limit",
 "enforced_checks": [{"id": "no-console-log", "kind": "forbid_pattern", "severity": "error", …}, …],
 "enforced_note": "These rules are machine-checked on every change: call check_changes before finishing and fix all `error` violations."}
```

`CLAUDE.md` has no rules of its own: it is `@AGENTS.md`, and the import is followed. `{"agent": "claude"}` shows what Claude Code gets: 1 file, 9 rules. `rules` scoped to `plugins/gemini` apply only inside that folder. An agent whose own file is thin reads the unified list to follow the team's rules anyway.

`enforced_by: []` on the Conventional Commits rule means no check is linked to it, although one exists (step 4 links it).

### 2. Read the findings

`agent_rules` lists warnings under `inconsistencies`. This repository has none, so here is what the common ones look like when they appear. Suppose someone added two lines to `AGENTS.md` and one to `CLAUDE.md`:

```text
AGENTS.md:  - **Hub routes live in `crates/gm/src/hub/routes.rs`.** Add new ones there.
AGENTS.md:  - Rebase on main before opening a pull request.
CLAUDE.md:  - Never rebase on main before opening a pull request.
```

`gm onboard --dry-run` then reports `agent rules  3 files (AGENTS.md, CLAUDE.md, plugins/gemini/GEMINI.md) · 2 warnings`, and `agent_rules` lists them:

```json
{"inconsistencies": [
  {"kind": "stale", "title": "AGENTS.md points to 1 path that doesn't exist",
   "rules": ["`crates/gm/src/hub/routes.rs` doesn't exist · **Hub routes live in `crates/gm/src/hub/routes.rs`.** Add new ones there."]},
  {"kind": "conflict", "title": "AGENTS.md and CLAUDE.md contradict each other",
   "rules": ["Rebase on main before opening a pull request."]}]}
```

| Finding | What to do |
|---|---|
| `stale`: a path, command or function the file names doesn't exist | Fix or delete the line. Every agent reads it on every task. |
| `conflict`: one file asks for what another forbids | Keep one rule, in one file, and have the others import it. |
| `missing`: "3 rules in AGENTS.md missing from GEMINI.md" | Copy the rules, or make that agent's file import the shared one. |
| `uncovered`: "4 agents get no project instructions" | Informational. This repository gets it for Cline, Continue, Junie and Aider. A one-line `.clinerules` that says "See AGENTS.md." covers Cline: the pointer is followed. |

The **Findings** tab of Agents → Agent context shows every finding, informational ones included, each with the lines it comes from. The full list is in [Findings](../guide/health.md#findings).

### 3. Fix them and check again

Edit the files, then look again with `gm onboard --dry-run` (it only reports) or `agent_rules`. The hub reads instruction files from the project's main checkout, so edits made in a worktree show up there once they reach that checkout; `gm onboard --dry-run` in the worktree counts them at once.

### 4. Turn a rule into a check

A prose rule can be skipped; a check can't. `AGENTS.md:8` says a new hub route needs a view in `web/` or a line in `AGENT_ONLY`. A script already tests that, so make it a `command` check, and link the existing commit message check to its rule with `source:`:

```yaml
# .gittem/checks.yaml (two entries)
  - id: conventional-commits
    description: 'Commit messages follow Conventional Commits 1.0.0, `type(scope): description`; see CONTRIBUTING.md'
    kind: commit_message
    types: [feat, fix, perf, refactor, docs, test, build, ci, chore, style, revert]
    source: AGENTS.md:5           # added
  - id: gui-shows-every-route
    description: A new hub route gets a view in web/, or a line in AGENT_ONLY saying why only agents need it
    kind: command
    run: node web/scripts/gui-coverage.ts
    paths: ['crates/gm/src/hub/api.rs', 'web/src/**']
    source: AGENTS.md:8
```

```text
$ gm check
gm check · 12 checks · change vs origin/main @ 4445cafb03 (`main` is the default branch: its copy on the remote) · 1 changed file · 136 ms
…
ok    conventional-commits  …  0 commits since 4445cafb03
plan  gui-shows-every-route  …  `gm verify` runs command checks, with CI's steps; `gm check` doesn't run commands
ok: 10 passed, 0 failed (0 error, 0 warn), 2 skipped
```

`gm check` and `check_changes` never run commands; [`gm verify`](../reference/cli.md#gm-verify) runs a command check when the change touches its `paths`. Once merged, `enforced_by` on both rules names the check, and the Quality score's "Enforced" part rises.

The **Checks** tab drafts a check for each prose rule a machine could verify (package managers, file length, immutable paths, import boundaries and others). Drafts are guesses from wording: read each one before you paste it, since a rule that says "don't" can be drafted as its opposite. Each kind is in the [checks reference](../reference/checks.md#kinds).

### 5. Agents check their change against the rules

Agent (MCP [`check_changes`](../reference/mcp.md#check_changes)), before saying it's done:

```json
{}
```

It gets `{ok, failing: [{id, rule, severity, violations, where: [{at, message, excerpt}]}], skipped, summary, hint, …}`, with `at` as `file:line`, and fixes every `error`. Command checks come back under `skipped` with `"status": "planned"`. Before committing, it checks the message:

```json
{"message": "Added pending route"}
```

```json
{"ok": false,
 "problems": [{"check": "conventional-commits", "severity": "error",
               "problem": "the first line needs a type, an optional scope and a colon, e.g. `fix(hub): keep the token out of logs`"}],
 "hint": "Rewrite the message as `type(scope): description` (e.g. …) and check it again."}
```

A person or a hook runs `printf 'Added pending route\n' | gm check --message-file -`, which prints the same and exits 1.

### 6. Write down what the code can't say

Some rules belong to one file, not to every session: they should reach an agent when it opens that file. That is a note.

Agent (MCP [`notes`](../reference/mcp.md#notes)):

```json
{"action": "add", "anchor": "crates/gm/src/hub/api.rs", "kind": "rule",
 "text": "A new route here needs a view in web/, or a line in AGENT_ONLY in web/scripts/gui-coverage.ts saying why only agents need it. `pnpm lint` in web/ fails otherwise."}
```

```text
Wrote `.gittem/notes/api-rs-a-new-route-here-needs-a-view-in-web-or-a.md`: a proposed rule note on `crates/gm/src/hub/api.rs`. A person accepts it with `gm notes verify`.
```

The note is a Markdown file in the change, reviewed like code. An agent's note stays proposed until a person runs `gm notes verify api-rs-a-new-route-here-needs-a-view-in-web-or-a`. Agents already see it, marked "proposed by an agent, not reviewed yet". A person writes one with `gm notes add crates/gm/src/hub/api.rs --kind rule -m "…"`.

Before changing code that looks odd, an agent asks why it is so (MCP [`why`](../reference/mcp.md#why) `{"anchor": "crates/gm/src/hub/api.rs#router"}`):

```text
Why `crates/gm/src/hub/api.rs#router` is like it is (lines 62–151):

Notes:
- A rule on `crates/gm/src/hub/api.rs` (around it, proposed by an agent): A new route here needs a view in web/, …
  [.gittem/notes/api-rs-a-new-route-here-needs-a-view-in-web-or-a.md]

Commits that changed lines 62–151 of `crates/gm/src/hub/api.rs`, newest first:
- 2026-12-20 … feat(resources): start Docker when an agent needs it, stop it when none does
  "Resources on demand (spec 7.12), container engines first. …"
…
```

`gm notes check` tells you when a note's code changed or went away, and is worth running in CI ([notes](../guide/context.md)).

### 7. See what agents were actually told

With the hooks installed, each moment of a session gets a short, deterministic context, and the hub keeps a ledger of it:

```text
$ gm context show edit --path crates/gm/src/hub/api.rs
gittem context (each item says why it's here):
- A rule note on `crates/gm/src/hub/api.rs`: A new route here needs … [on this file; proposed by an agent, not reviewed yet]
- `crates/gm/src/hub/api.rs` is imported directly by 22 files: … [you're editing this file]
- 7 enforced rules cover `crates/gm/src/hub/api.rs`: `rust-not-coupled-to-web` (error): …; … [`gm check` enforces these in CI]
- Files that usually change with `crates/gm/src/hub/api.rs`: `docs/reference/api.md` (4 of 5 commits), … [from the last 177 commits; a change here often needs them too]
```

```text
$ gm context ledger --limit 6
288a09e3  session_start  280 ms    720 ch  where (644 ch)
288a09e3  read            69 ms    792 ch  note:admin-of-a-linked-worktree-s-git-is-a-file-that (171 ch), …  (+2 already given)
288a09e3  edit            23 ms    774 ch  users:crates/gm/src/worktree/remove.rs#purge_trash (86 ch), rules:… (352 ch), cochange:… (118 ch)  (+3 already given)
288a09e3  stop           209 ms   1093 ch  BLOCKED stop-note-state:…:Orphaned (205 ch), …
```

Each line is a session, a moment, how long the answer took, its size, and each item with its key. `(+3 already given)` counts items left out because the session already had them; `BLOCKED` means the agent was held at stop, here because notes on code it changed need a look. If the instruction files still tell agents something the ledger shows they get anyway, cut it from the files.

### 8. Check the MCP servers each agent gets

Agents read MCP servers from their own files: `.mcp.json` (Claude Code), `.cursor/mcp.json`, `.vscode/mcp.json` (Copilot), `.gemini/settings.json`, `opencode.json`, `.codex/config.toml`, `.roo/mcp.json`. The **MCP servers** tab of Agent context (`GET /api/mcp`) shows which agent has which server. gittem's repository has none, so it's empty. In a repository where `.mcp.json` and `.cursor/mcp.json` name a `github` server and `.codex/config.toml` doesn't, it shows:

```text
MCP server `github` is missing for Codex
Configured in .mcp.json and .cursor/mcp.json, but not for every agent that has an MCP config.
```

Environment and header values never appear, only their names. A server defined differently in two files ("MCP server `github` is defined 2 different ways") means agents start different commands under one name.

## In the GUI

**Agents → Agent context** has it all: **Quality** (the score and each agent's size), **Findings**, **Checks** (results, violations and drafts), **Coverage**, **Files**, **Unified rules**, **MCP servers**, **Notes** (with a form to add one), **Told** (the ledger, per session) and **Toolchain**.

## What you used

| Tool or command | For | Feature | Reference |
|---|---|---|---|
| `agent_rules`, `gm tool agent_rules` | Files, rules, findings and checks per agent | [Agent context](../guide/health.md#agent-context) | [MCP](../reference/mcp.md#agent_rules), [API](../reference/api.md#agent-rules-and-mcp-configs-apirules-apimcp) |
| `gm onboard --dry-run` | A quick count of files and warnings | [Agent context](../guide/health.md#findings) | [CLI](../reference/cli.md#gm-onboard) |
| `.gittem/checks.yaml`, `gm check`, `check_changes` | Rules as checks, on the change and on commit messages | [Checks and verify](../guide/checks.md) | [Checks](../reference/checks.md), [CLI](../reference/cli.md#gm-check), [MCP](../reference/mcp.md#check_changes), [API](../reference/api.md#enforced-rules-gittemchecksyaml) |
| `gm verify` | Runs `command` checks | [Checks and verify](../guide/checks.md) | [CLI](../reference/cli.md#gm-verify) |
| `notes`, `gm notes` | Notes anchored to code | [Context engine, hooks and notes](../guide/context.md) | [MCP](../reference/mcp.md#notes), [CLI](../reference/cli.md#gm-notes) |
| `why` | Notes, commits and docs behind code | [Context engine, hooks and notes](../guide/context.md) | [MCP](../reference/mcp.md#why) |
| `gm context show`, `gm context ledger` | What hooks tell agents, and what they told them | [Context engine, hooks and notes](../guide/context.md) | [CLI](../reference/cli.md#gm-context) |
| `GET /api/mcp` | MCP servers per agent | [MCP servers](../guide/health.md#mcp-servers) | [API](../reference/api.md#agent-rules-and-mcp-configs-apirules-apimcp) |

## When things go differently

- **A rule shows `enforced_by: []` though a check covers it.** Add `source: FILE:LINE` to the check, or make its `description` say the same thing as the rule.
- **`gm check` exits 2.** The checks file is invalid. Fix the entry the error names; `check_changes` lists the same under `config_errors`.
- **`agent_rules` says nothing about your edit.** The hub reads the main checkout. Use `gm onboard --dry-run` in your worktree, or look again after the change reaches the main checkout.
- **A finding is right but intended**, such as a path in an example. Reword the line so it doesn't read as a reference, for example by putting the example in a code block.
- **`gm notes check` exits 1.** A note's code changed ("needs a look") or is gone ("orphaned"). Read it, then `gm notes verify ID` if it still holds, or edit or delete it. `gm notes check --fix` follows notes whose code moved.
- **The ledger is empty.** No hooks are installed for that agent: `gm context install claude --project` adds them for everyone who clones the repository.
- **The Quality score is low on Size.** An agent loads too much every session. Move rules that apply to one folder into a file in that folder, or into notes on the code they're about.
