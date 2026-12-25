# Context engine, hooks and notes

An agent doesn't know what your team knows about the code: that two settings must change together, that a file is generated, that a test is flaky, that a note on a function went stale. gittem's context engine tells it at the moment it matters (when a session starts, when you type a prompt, before it reads or edits a file, after an edit, before it stops), in a few short lines, each with the reason it's there. Notes are where your team writes down what the next person or agent shouldn't have to rediscover. This page is for anyone who sets up agents on a repository, and for agents that want to know where those lines come from.

| | |
|---|---|
| GUI | **Agents → Agent context**: **Told** (what each session was told), **Notes** (every note, its state, and a form to add one) |
| CLI | [`gm context`](../reference/cli.md#gm-context) (`install`, `show`, `ledger`), [`gm notes`](../reference/cli.md#gm-notes) |
| MCP | [`context`](../reference/mcp.md#context) for agents without hooks, [`notes`](../reference/mcp.md#notes), [`why`](../reference/mcp.md#why) |
| API | `POST /api/context`, `GET /api/context/ledger`, `GET` and `POST /api/notes`, `GET /api/why` ([routes](../reference/api.md#routes)) |

## How it works

The agent's hooks run `gm context hook` at each moment. It sends the hub the moment, the file, the prompt or the command, and the hub picks what to say from the code index, the notes, the enforced rules, git history and the work in flight. Selection is by rules and the dependency graph, not by a model. The answer goes back to the agent as extra context for that step; Claude Code shows it as the hook's "additional context".

With no hub, or a hub that doesn't answer in a few seconds, the hook prints nothing and exits 0, so the agent carries on as if there were no hook.

## Install the hooks

```sh
gm context install claude            # Claude Code
gm context install codex             # Codex
gm context install gemini            # Gemini CLI
gm context install claude --project  # this repository only, to commit for the team
gm context install claude --remove   # take gittem's hooks out again
```

| Agent | Your settings | With `--project` | Hook command |
|---|---|---|---|
| Claude Code | `~/.claude/settings.json` (or `$CLAUDE_CONFIG_DIR/settings.json`) | `.claude/settings.json` | `gm context hook` |
| Codex | `~/.codex/hooks.json` (or `$CODEX_HOME/hooks.json`) | `.codex/hooks.json` | `gm context hook --agent codex` |
| Gemini CLI | `~/.gemini/settings.json` | `.gemini/settings.json` | `gm context hook --agent gemini` |

In your own settings the command is `gm`'s full path, so an agent started from a launcher with a short `PATH` still finds it; in a project file it's plain `gm` when `gm` is on your `PATH`, so it works on every teammate's machine. For Claude Code, `install` adds six hooks:

```json
{
  "hooks": {
    "SessionStart":     [{ "hooks": [{ "type": "command", "command": "/usr/local/bin/gm context hook", "timeout": 10 }] }],
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "/usr/local/bin/gm context hook", "timeout": 10 }] }],
    "PreToolUse":  [{ "matcher": "Read|Edit|MultiEdit|Write|NotebookEdit|Grep|Bash", "hooks": [{ "type": "command", "command": "/usr/local/bin/gm context hook", "timeout": 5 }] }],
    "PostToolUse": [{ "matcher": "Edit|MultiEdit|Write|Bash", "hooks": [{ "type": "command", "command": "/usr/local/bin/gm context hook", "timeout": 5 }] }],
    "PostToolUseFailure": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "/usr/local/bin/gm context hook", "timeout": 5 }] }],
    "Stop":             [{ "hooks": [{ "type": "command", "command": "/usr/local/bin/gm context hook", "timeout": 30 }] }]
  }
}
```

Running `install` again adds nothing twice and brings an older install up to date. `--remove` takes out only the hooks whose command is gittem's, and leaves your other settings alone. Codex runs new hooks once you trust them with `/hooks` in Codex. The hooks find the hub through `GITTEM_HUB` (default `http://127.0.0.1:7420`) and its token through `GITTEM_TOKEN` or `~/.gittem/hub.token`.

The Claude Code plugin brings the same hooks. Use the plugin or `gm context install`, not both, or each hook runs twice ([setup](agents.md#setup)).

## Moments

| Moment | Claude Code | Codex | Gemini CLI | Budget |
|---|---|---|---|---|
| `session_start` | `SessionStart` | `SessionStart` | `SessionStart` | 2,500 |
| `compacted` | `SessionStart` after a compaction | same | `PreCompress`, given with the next prompt or tool result | 1,500 |
| `prompt` | `UserPromptSubmit` | `UserPromptSubmit` | `BeforeAgent` | 3,000 |
| `read` | before `Read` | before a shell `cat`, `head`, `tail`, `nl`, `sed`, `bat` or `less` of one file | `read_file` | 2,000 |
| `search` | before `Grep`, or a shell `grep`, `rg`, `git grep`, `ag` or `ack` | before a shell search | `grep_search`, `search_file_content`, or a shell search | 1,500 |
| `edit` | before `Edit`, `MultiEdit`, `Write` or `NotebookEdit` | before `apply_patch`, for each file it changes (three at most) | `write_file`, `replace` | 2,500 |
| `edited` | after `Edit`, `MultiEdit` or `Write` | after `apply_patch` | after `write_file`, `replace` | 1,500 |
| `did` | after a shell command that may write (anything but a plain read such as `cat`, `grep`, `sed -n` or `git diff`) | same | same | 2,000 |
| `tests` | before a shell test command (`pytest`, `cargo test`, `go test`, `pnpm test`, `gm test` and the like) | same | same | 2,000 |
| `filing` | before `gh issue create` or `gh pr create` | same | same | 2,000 |
| `tested` | after a shell test command, with its output | same | same | 2,000 |
| `failed` | after a shell command that exits with an error (`PostToolUseFailure`) | after one, when its result has the exit code | after one | 2,000 |
| `stop` | `Stop` | `Stop` | `AfterAgent` | 3,000 |

Before a shell command that throws away uncommitted work (`git reset --hard`, `git clean`, `rm -r`) the hook also takes a snapshot of the checkout, and after it tells the agent what is gone and how to [get it back](worktrees.md#going-back). Only this part needs no hub.

Budgets are in characters. Agents edit through the shell too (`sed -i`, `perl -pi`, a script, a formatter): after such a command the hub looks at which of the checkout's files it changed, a commit made in the same command included. It counts them as the session's edits, as it does with an edit tool's. A command that works in another checkout (`cd ../shop-fix && …`, `git -C ../shop-fix …`) is answered for that one. gittem remembers every checkout a session edited: a stop checks each of them and a compaction says where each stands, with the checkout named. When a `cd` can't be followed (`cd "$(mktemp -d)"`), nothing is claimed about the folder. Gemini CLI can't be told anything before a tool runs, so what it would be told before a read, search or edit comes with that tool's result. A command that needs Docker gets one more check before it runs: when the engine isn't running, gittem starts it ([resources on demand](resources.md)).

What each moment can contain, in brief:

| Moment | What it can say |
|---|---|
| `session_start` | the project, branch and files changed against the base; how far behind the base it is; other agents' work on the same files; the branch's pull request and its CI; unread messages for the branch; that the repository's commit hooks don't run here, with the command that fixes it; who is on the issue the branch is for |
| `compacted` | [where the work stands](#after-a-compaction) |
| `prompt` | where the files and functions the prompt names are, and the notes on them; if the best match is exact and leads the rest, other files that match; who is on an issue it names |
| `read` | the notes on the file, inside it, on its folders and on code it uses; the architecture docs that name it; that it's generated; the repository's own agent rules for its path |
| `search` | for a search for a name the index defines: where it's defined, who uses it, the notes on it |
| `edit` | the notes on what's changing; who uses it; a revert that changed the same function; a flaky test in the file; the files that usually change with it; the enforced rules for the path. An edit to a generated file is refused |
| `edited`, `did` | notes whose code the edit changed; the tests that use what changed; other agents' work on the same file, and whether it's the same lines; names the edit removes that other work still uses; [contracts it breaks](checks.md#breaking-changes-to-contracts), with who uses them; [a credential it adds](checks.md#credentials-in-a-change); new type and lint errors, with the next step, once the checkers have run |
| `filing` | the issue or pull request that is [there already](in-flight.md#the-same-work-twice) |
| `tests`, `tested` | tests known to be flaky; then whether each failure is the change's, fails on the base too, is flaky, or comes from this machine's setup |
| `failed` | the one thing that helps with [a command that failed](#when-a-command-fails), when gittem knows it |
| `stop` | for a session that edited files: the base moved and changed the same lines (with the rebase command), new type and lint errors, code edited since the last test run, failing rules, a changelog entry, broken doc references, notes that need a look; for any session, what it left outside the repository |

Every item in full: [the agent's view](agents.md#context-without-asking) and the [`context` tool](../reference/mcp.md#context).

## When a command fails

After a shell command fails, the agent gets at most one line, the one thing gittem knows about it:

| The failure | What gittem says |
|---|---|
| A failure that went away before | what ran between that failure and the same command passing: ``The same failure went away 2 days ago after `make migrate`.`` |
| A port that's taken | which program holds it, its pid and folder, and whether to use it, stop it or take another port |
| A package script that isn't there | the folder whose `package.json` has it, or this one's scripts with a close name |
| No `Cargo.toml`, `package.json`, `pyproject.toml` or the like where the command ran | the folder that has it |
| A path that doesn't exist, written from the wrong folder | the path from where the command ran, or where the only file with that name is |
| A program that isn't found | how this repository runs it (`uv run pytest`, `pnpm exec vite`), or the install that's missing |
| A module or package that isn't found | the environment to run in, or the install that's missing |
| Nothing answers on a port | the service of `gittem.toml` or the compose file that has that port, and the command to start it |
| The wrong package manager | the one the lockfile is for |

```text
gittem context (each item says why it's here):
- The `build` script is in `web/package.json`: `cd web && pnpm run build`. [read from the repository's package.json files]
```

Any other failure gets nothing: the command's own output says more. The same line isn't given twice in a session, not even after a compaction. A test command whose tests ran and failed gets the [label of each failure](tests.md) instead.

To know what ended a failure, the hub keeps, per repository in `~/.gittem/cmdfail/`, a hash of the failure and the commands that ran before the same command passed: two at most, and only when no code was edited in between, as then the edit was the fix. Commands that look like they hold a secret are never kept, nor is what a command printed. It stays on your machine.

`gm context show failed --command 'npm run build' --output -` answers for any command, with what it printed on stdin.

## After a compaction

When a long session's context is summarized, details go missing, and what the summary says may be out of date. Right after it, the agent gets the task's state as gittem knows it:

```text
gittem: your context was summarized. Where the work stands now:
- Branch `prices`: 3 files changed against `origin/main`, 1 not committed. This session edited `src/books.py`, `tests/test_books.py`. [read from git just now]
- The last test run (`uv run pytest`) failed: `tests/test_books.py::test_price`; files were edited since. [run 4 min ago, and no run after it passed]
- Notes on this work:
  - `src/books.py` (rule, needs a look: its code changed): Prices are in cents. [in `.gittem/notes/`; each comes whole when you next read or edit its code]
```

It also names other commands that failed and haven't passed since, and repeats what the session was told about [failed commands](#when-a-command-fails), as that's said once. It leaves out what the agent keeps on its own: its instruction files, the plan and the conversation's summary. A session that changed nothing gets nothing. Everything else gittem told it before starts over, and comes again when the agent next reads or edits that code.

What each agent allows differs. Claude Code and Codex start the session again after a compaction (`SessionStart` with `source: compact`), and the hook answers there. Their `PreCompact` and `PostCompact` hooks can't add context. Gemini CLI has only `PreCompress`, which can't add any either: gittem asks the hub then, keeps the answer, and gives it with the next prompt or tool result.

## A session, moment by moment

A Claude Code session in a worktree fixes the trash bug from [code intelligence](code-intelligence.md#from-an-issue-to-its-callers). You type "trash_days = 7 in gittem.toml is ignored, removed worktrees still go after 3 days. Check purge_trash." Before the agent has done anything, it gets:

```text
gittem context (each item says why it's here):
- `purge_trash` function at crates/gm/src/worktree/remove.rs:232 `pub fn purge_trash(repo: &Repo, days: u64) -> usize`; used in 1 other file that imports it: `crates/gm/src/worktree/mod.rs` [the prompt names `purge_trash`]
- …
- A decision note on `crates/gm/src/worktree/remove.rs#purge_trash`: The hub's upkeep and `gm worktree rm` both purge the trash. Both read `trash_days` with the same default (3): change them together. [on `purge_trash`, which the prompt names; proposed by an agent, not reviewed yet]
- Files that match the prompt, best first: `crates/gm/src/worktree/mod.rs` (TrashEntry, Repo.root), `crates/gm/src/hub/lifecycle.rs` (status, spawn_auto_setup), … [the best match is exact (defines purge_trash) and leads the rest; the others rank by text and the dependency graph, not by a model, and may be off. The `explore` tool shows their code]
```

Before it edits `remove.rs`, the notes it already has aren't repeated:

```text
gittem context (each item says why it's here):
- `purge_trash` is used in 1 other file that imports it: `crates/gm/src/worktree/mod.rs` [you're editing `purge_trash`; `find_references` lists each use]
- 6 enforced rules cover `crates/gm/src/worktree/remove.rs`: `rust-not-coupled-to-web` (error): … [`gm check` enforces these in CI]
- Files that usually change with `crates/gm/src/worktree/remove.rs`: `crates/gm/src/worktree/create.rs` (3 of 3 commits) [from the last 177 commits; a change here often needs them too]
```

After the edit, the decision note no longer matches its code:

```text
gittem context (each item says why it's here):
- The decision note on `crates/gm/src/worktree/remove.rs#purge_trash` describes code that changed (its code changed): "The hub's upkeep and …" Check it still holds, then `gm notes verify purge-trash-the-hub-s-upkeep-and-gm-worktree-rm`; if it doesn't, change `.gittem/notes/purge-trash-the-hub-s-upkeep-and-gm-worktree-rm.md` [notes are kept true with the code they describe]
```

When the agent tries to stop without dealing with it, the hook holds it back once:

```text
gittem: before you stop, this change still has:
- The decision note on `crates/gm/src/worktree/remove.rs#purge_trash` describes code that changed (its code changed): … [notes are kept true with the code they describe]
```

## Budgets and repeats

- **Each moment has a budget** (the table above). Items are ranked, and what doesn't fit is named at the end: ``(Left out for space: …. The `context` tool returns them.)``
- **An item is given once per session**, unless its text changes. A note that's shown before a read isn't shown again before the edit.
- **Hints about named code** (a file, a function, files that match a prompt) are given once per session even if they change, and at most three from one prompt to the next.
- **A cleared or compacted session starts over**: the agent forgot what it was told, so it's told again, except about [failed commands](#when-a-command-fails). After a compaction it first gets [where the work stands](#after-a-compaction).
- **Stopping is held once.** When the agent goes on because of the hook, the next stop isn't held again; it's held later only if the list changed. A session that only read isn't held.
- **A prompt nobody typed** (a background task's notification) gets nothing.

`[context]` in [`gittem.toml`](../reference/cli.md#project-settings) tunes it for the repository:

```toml
# gittem.toml
[context]
hints = "default" # exact: only names written as code and defined once; off: no hints
messages = "team" # teammates' messages agents are told about: team, all or off
agent_rules = true # point agents at the repository's rule files for a path
similar = true # who is on an issue already, and issues like the one being filed
```

## What agents were told

Every answer to a session, and every answer with something in it, goes to a ledger: the moment, each item's key and size, what was left out, what was already given, and how long the hub took.

```text
$ gm context ledger --session 288a09e3-…
288a09e3  session_start 280 ms  720 ch  where (644 ch)
288a09e3  prompt        346 ms  1241 ch  sym:crates/gm/src/worktree/remove.rs#purge_trash (187 ch), note:purge-trash-deletion-runs-in-the-background-a-pu (188 ch), note:purge-trash-the-hub-s-upkeep-and-gm-worktree-rm (198 ch), explore:d63484a9f0e02cbb (246 ch)
288a09e3  read          69 ms  792 ch  note:admin-of-a-linked-worktree-s-git-is-a-file-that (171 ch), note:had-commits-a-branch-made-and-never-committed-to (188 ch), note:worktree-folder-rule (174 ch)  (+2 already given)
288a09e3  edit          23 ms  774 ch  users:crates/gm/src/worktree/remove.rs#purge_trash (86 ch), rules:crates/gm/src/worktree/remove.rs (352 ch), cochange:crates/gm/src/worktree/remove.rs (118 ch)  (+3 already given)
288a09e3  edited        260 ms  830 ch  note-state:purge-trash-deletion-runs-in-the-background-a-pu:Orphaned (242 ch), note-state:purge-trash-the-hub-s-upkeep-and-gm-worktree-rm:Changed (432 ch)
288a09e3  stop          209 ms  1093 ch  BLOCKED stop-note-state:admin-of-a-linked-worktree-s-git-is-a-file-that:Orphaned (205 ch), …
```

`--json` adds each item's reason, the agent and the checkout. In the GUI, **Agents → Agent context → Told** lists the same answers with each item's reason, the tokens they came to, and the stops held and edits refused; click a session to see only its answers. The hub keeps the last 2,000 answers in memory and appends every one to `~/.gittem/context-ledger.jsonl`, which moves to `context-ledger.1.jsonl` at 20 MB.

An agent that gets something irrelevant or wrong can [say so](feedback.md): that session doesn't get it again, and you see which kinds of item earn their tokens.

## What an agent would be told

`gm context show` asks for a moment without a session, so it shows everything, even what a session would already have been given:

```text
$ gm context show edit --path crates/gm/src/worktree/cli.rs
gittem context (each item says why it's here):
- A question note on `crates/gm/src/worktree/cli.rs#empty_trash`: Should emptying the trash wait for the background deletions to finish? [on `empty_trash`, in this file; proposed by an agent, not reviewed yet]
- A rule note on `crates/gm/src/worktree/`: Worktree code runs from `gm worktree` and inside the hub alike: report progress through the `log` callback it is given, never print. [on `crates/gm/src/worktree/`, which holds this file]
- `crates/gm/src/worktree/cli.rs` is imported directly by 46 files: `crates/gm/src/notes.rs`, `crates/gm/src/up.rs`, … and 41 more [you're editing this file]
- 6 enforced rules cover `crates/gm/src/worktree/cli.rs`: … [`gm check` enforces these in CI]
(3 ms)
```

Use it to check what a new note or rule adds before an agent meets it. It takes `session-start`, `prompt` (with `--prompt TEXT`, or `-` for stdin), `read`, `edit`, `edited` and `failed` (with `--command` and `--output`). What's left before stopping depends on what a session edited, so `show stop` has nothing to say; the ledger shows the stops sessions were held at.

## Agents without hooks

An agent whose client has no hooks can ask for the same answer with the [`context`](../reference/mcp.md#context) tool, at the moments it chooses: `moment` and, as the moment needs, `path`, `prompt`, `pattern` or `command`. The tool always answers in full, like `gm context show`:

```text
$ gm tool context moment=read path=crates/gm/src/worktree/cli.rs
gittem context (each item says why it's here):
- A question note on `crates/gm/src/worktree/cli.rs#empty_trash`: Should emptying the trash wait for the background deletions to finish? [on `empty_trash`, in this file; proposed by an agent, not reviewed yet]
- A rule note on `crates/gm/src/worktree/`: … [on `crates/gm/src/worktree/`, which holds this file]
```

Your own tools can call `POST /api/context` with a `session` to get the once-per-session behaviour the hooks have.

## Notes

A note is a short Markdown file in `.gittem/notes/`, committed and reviewed with the code. Its front matter says what it's anchored to and keeps a fingerprint of that code:

```text
---
anchor: crates/gm/src/worktree/remove.rs#purge_trash
kind: decision
status: proposed
fingerprint: b6e8c8b9b81c2797
sketch: 059c1019…
at: 4445cafb03f4dc8c571fff661a9067e63de6b6cd
author: claude-code
created: 2026-12-20
---
The hub's upkeep and `gm worktree rm` both purge the trash. Both read `trash_days` with the same default (3): change them together.
```

| Kind | For |
|---|---|
| `decision` | a choice that was made, and why |
| `rule` | what code here must or mustn't do |
| `gotcha` | a trap the code doesn't show (the default) |
| `concept` | how something works, in words |
| `question` | something nobody has settled yet |
| `lesson` | what went wrong before; `gm notes import` writes these [from incident write-ups](#lessons-from-incidents) and from reverts |

| Anchor | Covers |
|---|---|
| `.` | the repository |
| `crates/gm/src/worktree/` | a folder |
| `src/billing/invoice.py` | a file |
| `src/billing/invoice.py#Invoice.total` | a function, method or class |
| `crates/gm/src/worktree/remove.rs#purge_trash > for[0] > if[0]` | a block inside a function |
| `crates/gm/src/worktree/remove.rs:236` | the innermost block or function at that line, saved as one of the two above |
| `code: datetime.now() in src/app/**` | every place that [pattern](#notes-on-patterns) matches |
| `table:orders` | the table, wherever it's defined and used; also a route, unit, package and [more](#notes-on-tables-routes-and-packages) |

A note applies to everything inside its anchor, and to code that uses what it's on: a note on `purge_trash` reaches whoever edits a function that calls it. A note on a function watches its body; one on a class, file or folder watches its public surface, so edits inside don't flag it. `--watch body`, `surface` or `none` changes that.

### Writing notes

```text
$ gm notes add 'crates/gm/src/worktree/remove.rs#purge_trash' --kind decision -m "The hub's upkeep and \`gm worktree rm\` both purge the trash. Both read \`trash_days\` with the same default (3): change them together."
.gittem/notes/purge-trash-the-hub-s-upkeep-and-gm-worktree-rm.md: decision note on `crates/gm/src/worktree/remove.rs#purge_trash` (proposed: a person accepts it with `gm notes verify`)
```

An agent writes the same with the `notes` tool (`action: add`, `anchor`, `text`, `kind`). A note written by an agent (gittem recognizes Claude Code, Codex, Cursor's agent, Gemini CLI, aider, opencode, goose and amp, or `GITTEM_AGENT` set) is `proposed`, with the agent as author. Agents still see proposed notes, marked "proposed by an agent, not reviewed yet". A person accepts one by running `gm notes verify <id>`, or by deleting the `status:` line in review. The **Notes** tab in the GUI lists every note with its state and kind, counts those that need a look and those agents proposed, and has a form to add one. Notes written for sgx or Serena, and architecture decision records, come in with [`gm notes import`](../reference/cli.md#gm-notes).

### Notes on patterns

Some things are true wherever a piece of code appears, not in one file: "use `utc_now()`, local time breaks the reports". A note on a pattern reaches an agent when it reads or edits a file with such a place, and right after an edit that writes a new one.

| Written as | Matches |
|---|---|
| `code: datetime.now()` | code of that shape, whatever its spacing, as [`ast_search`](code-intelligence.md) does: `$X` stands for one expression, `$$$` for any number. Not in comments or strings |
| `text: s3://reports` | those characters in a line, in any file git doesn't ignore |
| `regex: TODO\(\w+\)` | a regular expression, line by line |

End it with ` in GLOB` to say in which files (`in src/app/**`, `in **/*.py`; a glob has a `/` or a `*`). A pattern with a glob and no prefix is `code:`.

See where it matches before you save it:

```text
$ gm notes add 'datetime.now() in src/**' --dry-run
`code: datetime.now() in src/**`: 2 places in 2 files
  src/loans.py:12
  src/reports.py:8
$ gm notes add 'datetime.now() in src/**' --kind rule -m "Use \`utc_now()\`: local time breaks the monthly report."
.gittem/notes/datetime-now-use-utc-now-local-time-breaks-the-m.md: rule note on `code: datetime.now() in src/**`, 2 places in 2 files
```

The `notes` tool takes `dry_run` too, and the form in the GUI has **Show where**. A pattern that matches nothing is refused, unless the note is a `rule`: that also speaks about code nobody has written yet. One that matches in more than 200 files is refused without `--broad`, as a note seen everywhere says little; a note on the folder may be what you want.

The agent is told the note once a session, with the lines in the file it's in. The hook looks in that one file only, and parses it only when it has the pattern's words, so the size of the repository doesn't matter. Files over 512 KB aren't searched. `gm notes check` calls the note orphaned when nothing matches any more, except a rule, which has then done its work.

### From a note to a check

A rule that agents keep breaking should fail a check, not only be told. `gm notes to-check` drafts one from a note on a pattern and says what breaks it today:

```text
$ gm notes to-check datetime-now-use-utc-now-local-time-breaks-the-m --write
gittem.toml: added `datetime-now-use-utc-now-local-time`, turned off:

  - id: datetime-now-use-utc-now-local-time
    description: 'Use `utc_now()`: local time breaks the monthly report.'
    kind: code
    language: python
    rule: { pattern: 'datetime.now()' }
    paths: 'src/**'
    source: '.gittem/notes/datetime-now-use-utc-now-local-time-breaks-the-m.md'

1 place breaks it today. Few enough to fix in the same change, with `severity: error`.
It enforces nothing until a person commits it with `enabled = true`.
```

Without `--write` it only prints the draft. With it, the [check](../reference/checks.md) goes in with `enabled = false`, and the rest of the file stays as it was. Nothing is enforced until someone turns it on in a change that's reviewed like any other. `source` links the check to its note, so the same note isn't drafted twice. In the GUI, open the note and choose **Make it a check**.

A `text:` or `regex:` note becomes a `forbid_pattern`, which reads lines, those of the notes themselves aside. A `code:` note becomes a `code` check, in the languages the pattern is found in. A note on a file, a function or a table has no pattern to check.

### Notes on tables, routes and packages

"Only billing writes `orders.status`" is about a table, and no one file is the table. A note can be on what a system is made of. It reaches an agent that reads or edits the code that defines it, or the code that uses it.

| Anchor | On | Found in |
|---|---|---|
| `table:orders` | a database table | `CREATE TABLE` and `ALTER TABLE`, migration and schema libraries (Rails, Alembic, SQLAlchemy, Django, Drizzle, JPA, Entity Framework), SQL that names it, and the code that uses its model class |
| `route:POST /api/loans/{id}` | an HTTP route; without a method, all of them | the handler, and callers in another language ([services](code-intelligence.md)) |
| `graphql:loans` | a GraphQL field | the resolver, and the documents and code that ask for it |
| `unit:web` | a service, app, job or lambda, as `services` names it | every file in its folder |
| `dep:requests` | a package | the manifests that list it, and the files that import it |
| `env:SMTP_HOST` | an environment variable | the lines of code that read it |

```text
$ gm notes add table:loans --kind rule -m "Only the nightly job writes loans.late: the desk's screen reads a copy."
.gittem/notes/loans-only-the-nightly-job-writes-loans-late-the.md: rule note on `table:loans`, 6 places in 4 files
```

`--dry-run` shows the places first. A name that isn't there is refused, with the ones close to it. The agent sees why it gets the note: "this code uses the table `loans`, through `Loan` (line 31)".

A note on a table keeps a fingerprint of its definition: `gm notes check` says it needs a look when a migration or the model changes it. The others are orphaned when what they are on is gone. They're found by name, not by a type checker, so a table whose name is built at run time, or a package imported under a name of its own, is missed. The hub looks again in the background after each index, so a hook never waits for it.

### Lessons from incidents

A postmortem is read the week it's written. As a `lesson` note on the code it is about, it reaches whoever opens that code next year.

```text
$ gm notes import --from incidents
skipped docs/postmortems/network.md: it names no code here, and no fix whose files can be read
.gittem/notes/send-digest-digest-sent-twice.md: on `app/mailer.py#Mailer.send_digest`, from incident:docs/postmortems/digest.md
Imported 1. They're proposed: a person accepts each with `gm notes verify`
```

- **Where:** the folder you give, else `docs/postmortems/`, `docs/incidents/`, `docs/outages/`, `docs/retros/`, `postmortems/`, `incidents/` and the like, by year or not. An index and templates are left out.
- **What:** the write-up's own section on lessons, else prevention, else action items, else the root cause, in a few lines, with the cause and a link. Sections can be headings, labels in bold (`**Root cause:** …`) or front matter.
- **On which code:** the files and functions the text names, when they are here and only one fits. Naming none, the code files changed by the fix it links (`Fixed in #12`, or a commit). The note is anchored to the first and shown on up to four more (`also:`). A write-up that leads to no code is listed as skipped: on the whole repository, it would be in every session's way.
- Importing again skips what's in already.

**While it's fresh.** When a test failed on three or more versions of the code before it passed, or a change follows a revert of the same file within two weeks, the check before an agent stops offers once to write a lesson. The note is proposed; you accept it.

**The same cause twice** means a note wasn't enough. `gm notes check`, the import, the `notes` tool and the **Notes** tab name lessons whose causes share most of their words, and suggest the rule to write down, with a check when a machine can verify it.

### Keeping notes true

`gm notes check` compares every note with the code it's anchored to:

```text
$ gm notes check
orphaned     crates/gm/src/worktree/remove.rs#admin_of  (the symbol is gone)
moved        crates/gm/src/worktree/remove.rs#had_commits → crates/gm/src/worktree/remove.rs#branch_had_commits  (renamed to `branch_had_commits`, unchanged)
needs a look crates/gm/src/worktree/remove.rs#purge_trash  (its code changed)
5 notes: 2 current, 1 moved, 1 need a look, 1 orphaned
```

| State | Means | What to do |
|---|---|---|
| current | the code is as it was when the note was written or last verified | nothing |
| moved | the code was renamed, moved to another file, or followed through git's renames, unchanged | `gm notes check --fix` updates the anchor |
| needs a look | the code changed (`changed` in the API) | read the note; if it holds, `gm notes verify <id>`; if not, change it, then verify it |
| orphaned | the code is gone | move the anchor or delete the note |

`check` exits 1 when a note needs a look or is orphaned, so it can run in CI. Agents don't have to run it: after an edit they're told which notes their change made stale, and they're held once at stop if they haven't dealt with them, as in the session above.

## Why code is like it is

`why` gathers what explains a function, block, file or folder: the notes on it, inside it and around it; the last 12 commits that changed its lines (git follows a function's lines back through history), each with the pull request its subject names and the first paragraph of its message; and the docs that name it.

```text
$ gm tool why anchor='crates/gm/src/worktree/remove.rs#purge_trash'
Why `crates/gm/src/worktree/remove.rs#purge_trash` is like it is (lines 232–241):

Notes:
- A decision on `crates/gm/src/worktree/remove.rs#purge_trash` (on it, proposed by an agent): The hub's upkeep and `gm worktree rm` both purge the trash. …
  [.gittem/notes/purge-trash-the-hub-s-upkeep-and-gm-worktree-rm.md]

Commits that changed lines 232–241 of `crates/gm/src/worktree/remove.rs`, newest first:
- 2026-12-20 f8761ca7c3 Sam Rivera: fix(worktree): keep a removed worktree in the trash for a day at least
  "With `trash_days: 0` the hub emptied the trash on every pass, so a worktree removed a second earlier could not be restored."
…
```

The same answer is in the GUI under **Why it's like this** when you open a symbol on the Code page, and at `GET /api/why`.

## Limits

- Context is chosen by rules and the code graph. A hint about files that match a prompt can be off, and says so.
- The Codex and Gemini CLI hooks are tested against the payloads their documentation describes; Claude Code's are the ones used in gittem's benchmarks. Codex counts a shell `cat`, `head`, `tail`, `nl`, `sed`, `bat` or `less` of one file as a read; other ways of reading a file get nothing.
- What a hook can say depends on the hub's index: code the index leaves out has no symbols to hint at ([code intelligence](code-intelligence.md#how-the-index-works)).
- A slow hub costs the agent nothing but the context: the hook gives up and says nothing.
- Notes are files in the checkout. A note written in one worktree reaches agents in other checkouts once it's merged into theirs.
- The GUI can add notes but not accept a proposed one; run `gm notes verify` or edit the file.

## See also

- [The agent's view](agents.md): the whole workflow, with every item each moment can carry.
- [Code intelligence](code-intelligence.md): the tools agents use to find and read code.
- [Health](health.md): the other tabs of the Agent context page.
