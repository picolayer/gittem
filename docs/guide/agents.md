# The agent's view

This page is for people who run coding agents (Claude Code, Codex, and others) against a gittem hub, and for agent authors. It walks through one task end to end and says which tool to call at each step. Every tool is in the [MCP reference](../reference/mcp.md); every command in the [CLI reference](../reference/cli.md).

## Setup

```sh
claude mcp add gittem -- gm mcp --hub http://127.0.0.1:7420 --token <token>
```

Start the agent inside the checkout or worktree it works on. `conflicts`, `watch` and `wait_for` use that directory to find the agent's own branch and work.

If the hub serves several projects, tools use the default one unless you pass `project` (an id from `list_projects`).

## The workflow at a glance

The examples below are shortened responses; file and symbol names are illustrative.

| Step | Goal | Call |
|---|---|---|
| 1. Orient | Learn the repo without reading it all | `code_summary`, `services`, `search_symbols`, `symbol_context`, `file_outline` |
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

To find where something lives, search the index instead of grepping. It is faster on large repositories and returns definitions, not every mention.

```
search_symbols {"query":"retry_policy"}
→ [{"id":"s1a2…","name":"retry_policy","kind":"function","path":"src/client/retry.py","line":14,…}]

file_outline {"path":"src/client/retry.py"}
→ src/client/retry.py (python, 180 lines)
  10-90   class RetryPolicy  // How long to wait between attempts.
    24-41   def delay(self, attempt: int) -> float
```

Read code by symbol, not by file. Use `read_symbol` for one function's code, `find_references` for who calls it (grouped by the calling function), and `ast_search` for code by its shape. On the monorepo they put 87–97% fewer tokens in context than grep and reading files ([numbers](../reference/mcp.md#code-from-syntax-trees)).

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

**Enforced rules.** `check_changes` runs `.gittem/checks.yaml` against the files you changed:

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
→ {"event":{"kind":"ci_failed","title":"CI failed on feat/retry","url":"https://github.com/…/actions/runs/…",…}}
```

On timeout it returns `{"timed_out":true,"watch":"w-…","since":42}`. Call `wait_for` again with that `watch` and `since` to continue without missing events.

**Run `gm wait` as a background command** (any length):

```sh
gm wait --pr 123 --until merged,ci
```

It exits `0` on the event, `2` on a failure (CI failed, changes requested, a conflict), `124` on `--timeout`. Agents that support background commands are resumed when it exits.

**Have the hub resume the agent** with a wake command, so nothing has to stay running:

```
watch {"pr":123,"events":["ci_failed","changes_requested"],
       "wake":"claude -p 'PR #$GITTEM_PR: $GITTEM_EVENT_KIND. Read the failure and fix it.' --resume <session>"}
```

The hub runs the command as a job when the watch fires. The event is in `$GITTEM_EVENT_KIND`, `$GITTEM_PR`, `$GITTEM_EVENT_SEQ` and `$GITTEM_EVENT_B64` (base64 JSON). Watches expire after 24 hours by default (`hours` up to 168).

GitHub state is polled every 30 seconds while a watch exists, so expect events up to about 30 seconds after they happen on GitHub.

## A snippet for your AGENTS.md

Teams can paste this into `AGENTS.md` so every agent follows the workflow:

```markdown
## gittem
- Before editing files, call the gittem `conflicts` tool with the paths you plan to change.
- In a team: claim your task with `board`, `lease_paths` before changing shared code, and read `inbox` when woken by a `message`.
- Read `agent_rules` at the start of a task; call `design_system` before writing UI and `dependencies` before adding a package.
- Read code by symbol: `repo_map` to orient, `file_outline` before opening a large file, `read_symbol` and `find_references` instead of grep and whole-file reads, `ast_search` for code by its shape.
- Before you say you are done: `check_changes` (fix every `error`), then `gm test --affected`.
- After opening a PR, run `gm wait --pr <n> --until merged,ci` in the background instead of polling.
```

## For people running several agents

The GUI shows what the agents are doing:
- [Worktrees](in-flight.md#worktrees): every agent's checkout, whether it is active, and its PR.
- [Conflicts](in-flight.md#conflicts): which agents will collide.
- [Watches](in-flight.md#watches): what each agent is waiting for, and recent events.
- [Jobs](in-flight.md#jobs): wake commands and test runs, with output.
- [Agent context](health.md#agent-context): whether the instructions they read are any good.
