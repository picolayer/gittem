# The agent's view

This page is for people who run coding agents (Claude Code, Codex, and others) against a gittem hub, and for agent authors. It walks through one task end to end and says which tool to call at each step. Every tool is in the [MCP reference](../reference/mcp.md); every command in the [CLI reference](../reference/cli.md).

## Setup

Install gittem as a plugin. It brings the MCP server, the [context hooks](#context-without-asking) and a skill with the workflow below, and runs the `gm` installed on the machine (`cargo install --path crates/gm` installs `gm` and `gittem`):

```sh
# Claude Code
/plugin marketplace add picolayer/gittem
/plugin install gittem@gittem
# Codex
codex plugin marketplace add picolayer/gittem    # then install gittem from /plugins, and trust its hooks in /hooks
# Gemini CLI, from a clone of the repository
gemini extensions install ./plugins/gemini
```

The Claude Code plugin has been run in Claude Code. The Codex plugin and the Gemini CLI extension follow those tools' documented formats and haven't been tried in the agents themselves yet.

Or add the pieces yourself:

```sh
claude mcp add gittem -- gm mcp --hub http://127.0.0.1:7420 --token <token>
gm context install claude
```

Use one or the other: the plugin and `gm context install` together run each hook twice (`gm context install claude --remove` takes the installed ones out).

An agent in a container or on another machine, without `gm`, can read code from the hub [over HTTP](../reference/mcp.md#over-http).

Start the agent inside the checkout or worktree it works on. `conflicts`, `watch` and `wait_for` use that directory to find the agent's own branch and work.

If the hub serves several projects, tools use the default one unless you pass `project` (an id from `list_projects`).

### Context without asking

With hooks, the hub puts what matters in front of the agent at each moment, without the agent asking:

```sh
gm context install claude            # your Claude Code settings
gm context install claude --project  # or only this repository's .claude/settings.json
gm context install codex             # Codex: ~/.codex/hooks.json (or .codex/hooks.json with --project)
gm context install gemini            # Gemini CLI: ~/.gemini/settings.json (or .gemini/settings.json)
```

The same moments work in all three, with four differences:
- Codex has no read or search tools of its own. A `cat`, `sed -n`, `head`, `tail` or `nl` of one file through its shell counts as reading that file, and a `grep` or `rg` as a search. Its edits are patches, and each file a patch changes (three at most) gets its edit moment. Codex runs the hooks once you trust them with `/hooks`.
- Gemini CLI can't be told anything before a tool runs. What it would be told before reading, searching or editing comes with that tool's result instead. An edit to a generated file is still refused before it happens.
- After a compaction, Claude Code and Codex start the session again, so where the work stands comes right away. Gemini CLI doesn't, so it comes with the next prompt or tool result.
- Claude Code's hooks have been used in gittem's benchmarks. The Codex and Gemini CLI hooks are tested against the payloads their documentation describes, not yet with the agents themselves.

| Moment | What the agent is told |
|---|---|
| Session start | The project, branch and files changed so far; how far the branch is behind its base, with the rebase command when it's time ([`gm base`](../reference/cli.md#gm-base)); other agents' work on the same files; its pull request's CI; teammates' unread messages sent to its branch or about files it changes, each with the hub it came from and how to reply (`gm send`, or `send_message` when gittem's MCP tools are connected) |
| After a compaction | [Where the work stands](context.md#after-a-compaction): the branch, the files the session edited, the tests and commands that still fail, the notes on that work |
| Prompt | Where the files and functions the prompt names are, and the notes on them; when the prompt names code, other files that match it. A prompt that names no code gets nothing, and neither does a turn nobody typed (a background task's notification). Teammates on other machines whose work changes a file it names. That the base moved far enough to rebase, when it did |
| Before reading a file | The [notes](#notes) on it, on what's in it, on the folders holding it and on the code it uses; the architecture docs that name it; that it's generated, if it is; the repository's own [agent rules for its path](#the-repositorys-own-rules); a teammate's message from the last two weeks about it |
| Before a search | When the Grep tool or a `grep`, `rg` or `git grep` command looks for a name of code the index defines: where it's defined, the files that import and use it and the notes on it. A search of some files (paths, `--glob`, `--type`) gets only definitions it can find, also in generated code, which says what that is written from. A search of files outside the repository, or of a path that can't be told, plain words (`impact`, `Fix\|Bug`), a phrase and other commands get nothing |
| Before an edit | The notes on what's being changed; who uses that code; a revert in the last year that changed the same function, with the change it undid and why; that a test in the file is flaky, here or in CI; the files that usually change with this one in git history, and who commits to it most; the enforced rules for the path, and the repository's own agent rules for it. An edit to a generated file is refused, with what to do instead |
| After an edit | The notes whose code just changed, to check they still hold; the tests that use what changed; other agents' work on the same file, and whether it changes the same lines (which of you merges second has the conflict). Edits made through a shell command (`sed -i`, a script, a formatter, a commit) count too: the hub looks at what the command changed. A generated file edited that way is named, with what it's written from. Then, with the agent's next step, the type and lint errors the edit introduced, there or in the files that use it, once the project's checkers have run |
| Before a command that needs Docker | `docker`, `docker compose`, `kind` and the like: when the container engine isn't running, gittem starts it and waits a few seconds. When it's ready in time, the agent is told gittem started it; when it isn't, the command is refused with `gm resources need docker`, which waits for it. gittem stops it again when no session has used it for a while ([resources on demand](resources.md)) |
| Before a test run | The tests it runs that are [known to be flaky](../reference/cli.md#flaky-tests): they failed and passed on the same code. The files, packages, test names and filters of the command (`-k`, `-run`, `--skip`) count; when gittem can't tell what a command runs, it says nothing |
| After a test run | It records which tests failed and passed, and says of each failure whether it's the change's: [failing on the base too](../reference/cli.md#gm-failures) (with the run), flaky (here, [in CI](../reference/cli.md#gm-ci-flaky) or quarantined), this machine's setup (a service, a program, a port), or the change's own. So the agent leaves alone what isn't its doing. It says the same when a test passes right after failing on unchanged code |
| After a command that fails | The one thing that helps, when gittem knows it: what ended the same failure before, what holds the port, the folder that has the script or the file, how this repository runs a tool that isn't found, the service to start ([all of them](context.md#when-a-command-fails)). Otherwise nothing |
| Before stopping | For a session that edited files, what's left: that the base moved and changed the same lines, so the branch should be rebased now (with the command), not by whoever merges it; new type and lint errors, code edited since the last test run (with the tests that use it), failing rules in the files it edited, a changelog entry, doc references the change broke, notes on changed code that need a look. The agent is held back once with the list, and again only if the list changes. A session that only read isn't held. Any session that left something outside the repository that is usually only for a session (a container, a background server, a hub watch, a job still running) is held once with it and the command that undoes it, and what else it made there is counted ([`gm effects`](../reference/cli.md#gm-effects)) |

Every item says why it's there. Each is given once per session, within a budget per moment, and chosen by rules and the code graph, not by a model. The hooks answer in 10–20 ms around a file and under 0.1 s for a prompt. With no hub they print nothing and the agent carries on. `gm context ledger` shows what agents were told. Agents without hooks can ask for the same thing with the [`context`](../reference/mcp.md#context) tool.

Every count says what it counts. A file is "imported directly by" the files whose imports resolve to it, and a package's `__init__.py` or `index` file that imports it adds the files that import it through that; where a language's imports aren't resolved, the count is of files that use the names it defines, matched by name. A function is "used in N other files that import it", and the files that only use its name are counted apart. A method that several classes have is only said to be used by files that mention its class; when no file does, nothing is said about who uses it. Comments, strings and docs are never counted, so `git grep` finds more.

A prompt or a search only gets a hint about a name when it plainly names code: the name is written like code (`snake_case`, `CamelCase`, `Class.method`, `call()`, in backticks, or after `def`/`class`), it isn't a common English or programming word, the index defines it in three places at most, 50 files at most use it, it isn't the name of a branch or a tag, and it isn't defined only in tests. In a long pasted text only names in backticks, calls and `Class.method` count. A session gets at most three such hints from one prompt to the next, and never the same one twice. `hints` under `[context]` in [`gittem.toml`](../reference/cli.md#project-settings) makes them stricter (`exact`: names written as code on purpose and defined once) or turns them `off`.

A session on a change that added a `print(` and deleted a file the architecture doc names:

```
gittem: before you stop, this change still has:
- Enforced rules fail on the change: `no-print`: 1 violation (src/app.py:11: `print(` is not allowed here) [`gm check` fails in CI; `check_changes` has every violation]
- Docs reference files this change removes or renames: `docs/architecture/overview.md`:3 names `src/old.py` (deleted) [`gm docs check --fix` rewrites renamed ones]
```

#### The repository's own rules

Before a file is read or edited, the agent is pointed at the rule files the repository keeps for that path, whichever agent wrote them: `.claude/rules/*.md` whose `paths:` match, `.cursor/rules/*.mdc` whose `globs:` match, `.github/instructions/*.instructions.md` whose `applyTo:` matches, and the `CLAUDE.md`, `AGENTS.md` and `GEMINI.md` of the folders holding the file. Each item names the file, what it's about and its first rules. The most specific come first (the ones covering the fewest files), three at a time, each once per session. Rule files every session loads anyway, the root's and those without paths, aren't repeated. Nor are the ones the agent loads on its own for that file: Claude Code gets no `.claude/rules` or folder `CLAUDE.md` from gittem, Gemini CLI no folder `GEMINI.md`. `agent_rules = false` under `[context]` in [`gittem.toml`](../reference/cli.md#project-settings) turns this off.

### Notes

A note is what the next person or agent shouldn't have to rediscover: a decision, rule, gotcha, concept, question or lesson. It's a Markdown file in `.gittem/notes/`, reviewed and merged with the code. Its anchor can be the repository (`.`), a folder, a file, a function (`path#Class.method`), or a block inside a function:

```sh
gm notes add 'src/ingest/batch.py:42' -m "3 retries match the device firmware's backoff; change both or neither." --kind decision
# .gittem/notes/flush-3-retries-match-the-device-firmware-s-back.md: decision note on `src/ingest/batch.py#Batcher.flush > for[0]`
```

The anchor can also be a pattern, for every place it matches: `code: datetime.now() in src/app/**`, `text: …` or `regex: …` ([notes on patterns](context.md#notes-on-patterns)). Or it can be something no one file is: `table:orders`, `route:POST /api/loans`, `unit:web`, `dep:requests` ([which there are](context.md#notes-on-tables-routes-and-packages)).

`path:LINE` anchors the innermost loop, condition or other block at that line, or the function. A note applies to everything inside its anchor, and to the code that uses what it's on: a note on `send_batch` reaches whoever edits a function that calls it.

Each note keeps a fingerprint of its code without comments, docstrings, whitespace or its own name. `gm notes check` sorts the notes into four states:
- **current:** the code is unchanged;
- **moved:** followed through git's renames, a rename in place or a move to another file, and `--fix` updates the anchor;
- **needs a look:** what it describes changed;
- **orphaned:** the code is gone.

A note on a function watches its body. One on a class, file or folder watches its public surface, so edits inside don't flag it; `--watch body` changes that. Agents' notes start as proposed; `gm notes verify <id>` records that a note still holds, and accepts it when a person runs it.

Notes already written for sgx or Serena, and architecture decision records, come across with `gm notes import` ([cli](../reference/cli.md#gm-notes)). `gm notes import --from reverts` proposes a lesson for each revert of code in the last year, on the functions it changed, saying what was undone, when, and why when the revert's message says; `--from incidents` does it for [incident write-ups](context.md#lessons-from-incidents).

## The workflow at a glance

The examples below are shortened responses; file and symbol names are illustrative. By default an agent's tool list shows `explore`, `read_symbol`, `find_references`, `check_changes` and `notes`; it reaches the other tools in this guide through the `gittem` tool, as in `gittem {"tool": "conflicts", "args": {"paths": "src/api"}}` ([which tools an agent sees](../reference/mcp.md#which-tools-an-agent-sees)).

| Step | Goal | Call |
|---|---|---|
| 1. Orient | Learn the repo without reading it all | `code_summary`, `services`, `explore`, `search_symbols`, `symbol_context`, `file_outline` |
| 2. Learn the rules | Follow the team's rules, even ones missing from your own instruction file | `agent_rules`; `design_system` before UI; `dependencies` before adding a package |
| 3. Check for collisions | Avoid files other agents are changing | `conflicts` with `paths` |
| 4. Make the change | See what you are about to break | `symbol_context` for each symbol you change |
| 5. Verify | Fix rule violations and run only the tests you affected | `check_changes`, `detect_changes`, `gm test --affected` or `run_job {affected: true}`, `comments {kind: "placeholders"}` |
| 6. Before pushing | Make sure the target didn't move under you | `conflicts` |
| 7. After opening a PR | Be woken when CI, review or a conflict changes, without polling | `wait_for`, `gm wait`, or `watch` with `wake` |

## 1. Orient

Start with the shape of the repository, then narrow down.

```
code_summary {}
→ {"files":22497,"symbols":257658,"languages":{"python":8147,"csharp":6036,"tsx":4472,…}}

services {}
→ {"units":[{"name":"dashboard","kind":"web-app",…},{"name":"api","kind":"service",…}],"lambda_fleets":[…],"links":[…]}
```

To find the code for a task or an issue, pass its text to `explore`: it returns the files to read, best first, with their matching functions and code. To find where a known name lives, search the index instead of grepping. It is faster on large repositories and returns definitions, not every mention.

```
search_symbols {"query":"retry_policy"}
→ [{"id":"s1a2…","name":"retry_policy","kind":"function","path":"src/client/retry.py","line":14,…}]

file_outline {"path":"src/client/retry.py"}
→ src/client/retry.py (python, 180 lines)
  10-90   class RetryPolicy  // How long to wait between attempts.
    24-41   def delay(self, attempt: int) -> float
```

Read code by symbol, not by file. Use `read_symbol` for one function's code, `find_references` for who calls it (grouped by the calling function), and `ast_search` for code by its shape. On five public repositories they put 94–97% fewer tokens in context than ripgrep and reading files ([numbers](../reference/mcp.md#code-from-syntax-trees)).

```
repo_map {"path":"src/client"}            → the folder's main files and signatures
read_symbol {"name":"RetryPolicy.delay"}  → just that method, with line numbers
find_references {"name":"delay"}          → each use, under the function it is in
ast_search {"pattern":"time.sleep($S)","lang":"python"}
```

## 2. Learn the rules

Your own instruction file (`CLAUDE.md`, `AGENTS.md`, ...) may be incomplete or stale. `agent_rules` gives the union of every agent's instructions, where each rule comes from, contradictions between files, and which rules are machine-checked.

```
agent_rules {"agent":"claude"}
→ {"rules":[{"rule":"Use pnpm, not npm","from":["AGENTS.md:12"],"enforced_by":["pnpm-only"]},…],
   "inconsistencies":[…],
   "enforced_checks":[…],
   "enforced_note":"These rules are machine-checked on every change: call check_changes before finishing …"}
```

Before writing UI, call `design_system {"app":"web"}`: it returns the DESIGN.md guide with the components, variants and tokens to reuse. Before adding or upgrading a package, call `dependencies {"name":"<package>"}`: it shows the version already pinned, its license against the project license, and known vulnerabilities.

## 3. Check for collisions before editing

Other agents and open pull requests may already be changing the files you plan to touch.

```
conflicts {"paths":"src/client/retry.py,uv.lock"}
→ {"paths":{"src/client/retry.py":[],"uv.lock":[ …19 other pieces of work… ]}}
```

An empty list means nobody else is changing that path. If someone is, prefer a different approach, keep your edits out of their line ranges, or coordinate. Lockfiles in many pieces of work are normal: regenerate them after rebasing instead of merging them by hand.

**With a team** ([Team](team.md)):
- `conflicts` also lists teammates' in-flight work and leases on your paths, under `teammates`.
- Claim the task on the `board` before starting, so no one else does it twice.
- Call `lease_paths` before changing shared code.
- When someone else is on the same files, `send_message` them instead of guessing.

## 4. Make the change

Before changing a function's signature or behavior, check its blast radius:

```
symbol_context {"name":"retry_policy"}
→ {"references":{"total":31,"files":12,"by_file":[{"path":"src/jobs/sync.py","lines":[44,90],…},…]},"impacted_files":12}
```

If the name is ambiguous you get the candidates back; call again with an `id` or a `path` fragment. References are matched by name, so treat the list as an upper bound.

## 5. Verify before you say you are done

**Enforced rules.** `check_changes` runs `gittem.toml` against the files you changed:

```
check_changes {}
→ {"ok":false,"failing":[{"id":"no-console-log","severity":"error",
     "where":[{"at":"web/src/pages/jobs.tsx:88","excerpt":"console.log(job)","message":"…"}]}],
   "hint":"Fix the `error` violations above … and run check_changes again."}
```

Fix every `error` violation. For a deliberate exception, put `gittem-allow: <check id>` in a comment on or above the line.

**Affected tests.** Run only the tests your change can reach:

```sh
gm test --affected --plan                          # what would run, and why
gm test --affected --cmd "uv run pytest -q {tests}"
```

Or, to run them on another machine (an always-on box or a cloud node) from the agent:

```
run_job {"affected":true,"command":"uv run pytest -q {tests}"}
→ {"job":{"status":"succeeded","exit_code":0,"node_name":"mac-mini",…},"output_tail":"…"}
```

`detect_changes {}` shows the same analysis without running anything: changed symbols, impacted files by depth, selected tests and the commands to run them.

**Leftovers.** `comments {"kind":"placeholders","path":"src/client"}` finds text such as "... rest of the code unchanged" left where code should be.

## 6. Before pushing

Call `conflicts {}` with no arguments. It answers for your own work:

```
→ {"you":{"branch":"feat/retry","target":"origin/main","behind":3,"rebase_conflicts":["src/client/retry.py"],
          "overlaps":[…],"advice":"Your target changed the same lines: rebase onto it now, while the conflict is small."},…}
```

If `rebase_conflicts` is not empty, rebase now.

## 7. After opening a pull request

Don't poll GitHub. Pick one of three ways to be woken:

**Block in the tool call** (up to about 10 minutes per call):

```
wait_for {"pr":123,"events":["ci_failed","ci_passed"]}
→ {"event":{"kind":"ci_failed","title":"CI failed on feat/retry","url":"https://github.com/…/actions/runs/…",
            "failure":"Job `test` failed at step `Run tests` …\nFailing test: `tests/test_retry.py::test_backoff` …",…}}
```

A `ci_failed` event carries `failure`. That is why the run failed, read from its logs: each failed job's failing tests, with their assertions and the lines around them, or the errors that stopped it. The agent can start fixing without reading the log. The MCP tool `ci_failure` and `gm ci` give the same for any branch, PR or run ([mcp](../reference/mcp.md#ci_failure)).

On timeout it returns `{"timed_out":true,"watch":"w-…","since":42}`. Call `wait_for` again with that `watch` and `since` to continue without missing events.

**Run `gm wait` as a background command** (any length):

```sh
gm wait --pr 123 --until merged,ci
gm wait --pr 123 --until ready     # CI, the reviews the team waits for, every thread answered
```

It exits `0` on the event, `2` on a failure (CI failed, changes requested, a conflict, not ready, with what needs you and the review threads to answer), `124` on `--timeout`. Agents that support background commands are resumed when it exits.

**Have the hub resume the agent** with a wake command, so nothing has to stay running:

```
watch {"pr":123,"events":["ci_failed","changes_requested"],
       "wake":"claude -p 'PR #$GITTEM_PR: $GITTEM_EVENT_KIND. Read the failure and fix it.' --resume <session>"}
```

The hub runs the command as a job when the watch fires. The event is in `$GITTEM_EVENT_KIND`, `$GITTEM_PR`, `$GITTEM_EVENT_SEQ` and `$GITTEM_EVENT_B64` (base64 JSON). Watches expire after 24 hours by default (`hours` up to 168).

**Park, and start the next task.** With gittem's hooks installed, a Claude Code agent doesn't need its session id: `watch {"resume": true}` from its worktree has the hub resume that session there, headless, when CI fails, changes are requested or a conflict appears ([park](in-flight.md#three-ways-to-be-woken)).

GitHub state is polled every 30 seconds while a watch exists, so expect events up to about 30 seconds after they happen on GitHub.

## A snippet for your AGENTS.md

Teams can paste this into `AGENTS.md` so every agent follows the workflow:

```markdown
## gittem
- Need a worktree of your own? Make it with the gittem `worktrees` tool (`new`), not `git worktree add`, and work in the path it returns. `remove` it when the work has landed.
- Before editing files, call the gittem `conflicts` tool with the paths you plan to change.
- In a team: claim your task with `board`, `lease_paths` before changing shared code, and read `inbox` when woken by a `message`.
- Read `agent_rules` at the start of a task; call `design_system` before writing UI and `dependencies` before adding a package.
- Read code by symbol: `repo_map` to orient, `file_outline` before opening a large file, `read_symbol` and `find_references` instead of grep and whole-file reads, `ast_search` for code by its shape.
- Before you say you are done: `check_changes` (fix every `error`), then `gm test --affected`.
- When a test fails and nothing has said whose it is: `gm failures` (MCP `failures`), with `--baseline` to run it on the base.
- After opening a PR, run `gm wait --pr <n> --until ready` in the background instead of polling. It says what needs you (failed CI, review threads) or that the PR is ready to merge as the repository defines it.
```

## For people running several agents

The GUI shows what the agents are doing:
- [Worktrees](in-flight.md#worktrees): every agent's checkout, whether it is active, and its PR.
- [Worktree lifecycle](worktrees.md): worktrees ready in a second with their own ports, for agents and for Claude Code, T3 Code, Orca and Conductor (`gm worktree integrate`).
- [Conflicts](in-flight.md#conflicts): which agents will collide.
- [Watches](in-flight.md#watches): what each agent is waiting for, and recent events.
- [Jobs](in-flight.md#jobs): wake commands and test runs, with output.
- [Agent context](health.md#agent-context): whether the instructions they read are any good.
