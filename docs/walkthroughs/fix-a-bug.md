# Fix a bug: from an issue to a merged pull request

This walkthrough follows one bug from the issue text to a pull request that is ready to merge, with a coding agent doing the work and gittem's tools at each step. It is for people who hand bugs to agents and want to know what the agent should call, and for agents that fetch this page to learn the loop. Each step shows the agent's call, the command a person runs for the same answer, and what comes back.

## Scenario

A user files an issue on gittem: "`gm wait --until ready` ignores our `ready:` section when a reviewer has `within: 1h 30m`. It says `ready:` doesn't parse (`isn't a duration like 15m or 1h`). `within: 1h30m` works." You hand the issue to a Claude Code agent with gittem's plugin. The hub serves gittem's repository from `~/src/gittem`, the main checkout is clean at `origin/main`, and nobody else is working on that code.

## What you need first

- A hub with the repository added, and the agent connected over MCP and hooks: [quick start](../guide/getting-started.md), then [an agent's workflow](../guide/agents.md#setup).
- `gh` signed in, or `GITHUB_TOKEN` set, for the pull request and CI steps.

Agent calls are written `tool {arguments}`. `explore`, `read_symbol`, `find_references`, `check_changes` and `notes` are listed to the agent by default; it reaches every other tool through the `gittem` tool ([which tools an agent sees](../reference/mcp.md#which-tools-an-agent-sees)). A person gets the same answer with [`gm tool NAME key=value`](../reference/cli.md#gm-tool) or the dedicated command. Outputs are real runs on gittem's repository, shortened with `…`, except from step 10 on: those follow gittem's formats, for a made-up pull request #57.

## Steps

### 1. Start in a worktree of its own

**Goal:** a checkout for this fix, with packages installed and its own ports, that doesn't touch your main checkout or other agents' work.

```sh
gm worktree new fix/within-spaces -x claude
```

```text
~/src/gittem.worktrees/fix-within-spaces  (fix/within-spaces, copied from the template in …)
  …
  local services run on their port + 10
```

`-x claude` starts the agent in the new folder. An agent that makes its own calls `gittem {"tool": "worktrees", "args": {"action": "new", "branch": "fix/within-spaces"}}` and works in the `path` it returns. Either way the agent runs inside the worktree, because `conflicts`, `watch` and `wait_for` find its branch from that folder.

### 2. Find the code from the issue text

```text
explore {"query": "gm wait --until ready ignores our ready: section when a reviewer has within: 1h 30m. It says ready: doesn't parse (isn't a duration like 15m or 1h). within: 1h30m works.", "limit": 4, "budget": 1500}
```

```sh
gm tool explore query="gm wait --until ready ignores our ready: section …" limit=4 budget=1500
```

```text
1. crates/gm/src/ready.rs  (words: 1h, 30m, 15m, 1h30m, reviewer, ready)
   251-273 seconds  pub fn seconds(s: &str) -> Option<i64>
   77-97 Reviewer  pub struct Reviewer
   318-333 parse  pub fn parse(yaml: &str) -> Result<Option<Definition>, String>
2. crates/gm/src/ready/tests.rs  (words: 15m, 1h30m, reviewer, ready, within, says)
   158-166 reads_the_definition_and_says_what_is_wrong_with_it  fn reads_the_definition_and_says_what_is_wrong_with_it()
…
The best matches' code:
…
```

The first file stands out, and its first function parses durations. Each file says why it's listed, here the issue's words it contains. The code of the best matches follows, within `budget` characters.

### 3. Read the function and who calls it

```text
read_symbol {"name": "seconds", "path": "ready.rs"}
```

```text
crates/gm/src/ready.rs:251-273  function seconds
250	/// `15m`, `1h`, `90s`, `1h30m` in seconds.
251	pub fn seconds(s: &str) -> Option<i64> {
…
260	        total += v * match c {
…
265	            _ => return None,
```

Any character other than a digit or a unit returns `None`, so the space makes the whole value invalid. Next, who depends on it:

```text
find_references {"name": "seconds", "path": "ready.rs"}
```

```text
function seconds — crates/gm/src/ready.rs:251  pub fn seconds(s: &str) -> Option<i64>
2 uses shown in 1 files; 4 more same-name matches in files that don't import its file are left out (all: true shows them); matched by name, not checked by a language server: rust-analyzer stopped

crates/gm/src/ready.rs
  in parse
    324	&& seconds(w).is_none()
  in judge
    511	let within = r.within.as_deref().and_then(seconds).unwrap_or(WITHIN);
…
```

`parse` rejects the definition and `judge` uses the duration while waiting, so one fix covers both. The person's commands are `gm tool read_symbol name=seconds path=ready.rs` and `gm tool find_references name=seconds path=ready.rs`. "Matched by name" means no language server answered (here rust-analyzer isn't installed for the toolchain the repository pins), so uses are found by name and imports.

### 4. Check that nobody else is on this code

```text
gittem {"tool": "conflicts", "args": {"paths": "crates/gm/src/ready.rs"}}
```

```sh
gm tool conflicts paths=crates/gm/src/ready.rs
```

```json
{"paths": {"crates/gm/src/ready.rs": []}, "target": "origin/main"}
```

An empty list means no other worktree or open pull request changes the file. When one does, see [run agents in parallel](parallel-agents.md).

### 5. Make the edit

The agent uses its own edit tool, or `edit`, which replaces a function by its anchor instead of matching its text:

```text
gittem {"tool": "edit", "args": {"action": "replace", "anchor": "crates/gm/src/ready.rs#seconds", "code": "/// `15m`, `1h`, `90s`, `1h30m` or `1h 30m` in seconds.\npub fn seconds(s: &str) -> Option<i64> {\n…"}}
```

```text
Replaced `seconds`: crates/gm/src/ready.rs:250–277 now reads:
…
  258          if c.is_whitespace() && n.is_empty() {
  259              // A space between parts (`1h 30m`), not inside a number.
  260              continue;
  261          }
…
```

It adds `seconds("1h 30m") == Some(5400)` and `seconds("1 30m") == None` to the test `explore` found. Before the edit, the [context hooks](../guide/agents.md#context-without-asking) told it which files import `ready.rs` and which enforced rules cover it.

### 6. Check the change against the team's rules

```text
check_changes {}
```

```sh
gm check
```

```text
gm check · 11 checks · change vs origin/main @ 4445cafb03 (`main` is the default branch: its copy on the remote) · 2 changed files · 253.6 ms
…
ok: 10 passed, 0 failed (0 error, 0 warn), 1 skipped
```

Both check the agent's own worktree. Before committing, the agent checks its message: `check_changes {"message": "fix(ready): accept a space between the parts of within"}` answers `{"ok": true, "problems": [], …}`.

### 7. Run the tests the change reaches

```sh
gm test --affected --plan
```

```text
gm test: no test files selected; 1 affected package(s) run their own tests against `origin/main` (the default branch of `origin`) (index 70 ms, analysis 198 ms)
gm test: runs `cargo test -p gm`: 2 of its files changed, 136 use the change
cargo test -p gm
```

Rust tests live next to the code, so the selection is the crate; in Python or TypeScript it names test files. `gm test --affected` runs the plan and exits with the tests' own code. The agent's call for the selection is `gittem {"tool": "detect_changes", "args": {}}`, which answers for its own worktree. To run the tests on another machine, `gittem {"tool": "run_job", "args": {"affected": true}}` waits for the job and returns its last 200 lines; it selects for the node's copy of the project, so it suits a change in the main checkout ([tests a change affects](../guide/tests.md#on-another-machine-run_job-with-affected)).

### 8. Run what CI would run, before the push

```sh
gm verify --plan
```

```text
gm verify: 2 changed files against origin/main (4445cafb0), the default branch of `origin`. CI would start 3 jobs in ci.yml. The repository's own checks: clippy. Tests the change reaches: 0 of 4 test files.
…
ci.yml · gm (macos-latest)
  test   cargo test -p gm --locked
         1 crate: gm
…
Left out:
  sets up the runner (11): …
```

`gm verify` runs the plan and ends with `gm verify: N steps passed in …`, or with the failing tests and the lines that say why. The agent's call is `gittem {"tool": "verify", "args": {}}`; on a committed tree the hub runs it and keeps a signed result ([checks and verify](../guide/checks.md#gm-verify-what-ci-would-run-run-here)).

### 9. Push and open the pull request

Right before the push, `conflicts` with no arguments answers for the agent's own branch:

```text
gittem {"tool": "conflicts", "args": {}}
→ {"target": "origin/main", "you": {"branch": "fix/within-spaces", "behind": 0, "overlaps": [], "rebase_conflicts": [], "breaks": [],
   "advice": "No line conflicts with other in-flight work.", …}, "likely_conflicts": [], "breaks": [], "hotspots": []}
```

```sh
gm changelog add -t fixed '`within:` in `ready:` accepts a space between its parts, as in `1h 30m`.'
git commit -am "fix(ready): accept a space between the parts of within"
git push -u origin fix/within-spaces
gh pr create --fill
```

A change users notice gets a [changelog entry](../guide/changelog.md#entries). Say the pull request is #57.

### 10. Wait for CI without polling

```text
gittem {"tool": "wait_for", "args": {"pr": 57, "events": ["ci_failed", "ci_passed"]}}
```

```sh
gm wait --pr 57 --until ci        # as a background command: the agent resumes when it exits
```

`wait_for` blocks for up to 590 seconds (default 540). When nothing has happened yet, it returns a watch to continue from, so no event is missed in between:

```json
{"timed_out": true, "watch": "w-d539fce2", "since": 2, "hint": "call wait_for again with this watch and since to keep waiting; left alone, the watch expires in 10 minutes"}
```

`gm wait` prints `gm: waiting for ci_failed, ci_passed on #57 (watch w-…)` and exits `0` when CI passes, `2` when it fails and `124` on `--timeout` ([exit codes](../guide/ci.md#gm-wait-a-command-that-exits)). To stop waiting altogether, the agent parks with `gittem {"tool": "watch", "args": {"resume": true}}`: the hub resumes this session in its worktree when CI fails, changes are requested or a conflict appears ([park](../guide/ci.md#watch-wake-a-parked-agent)).

### 11. If CI fails, read why

A `ci_failed` event carries the failing jobs and tests. For any branch, pull request or run:

```text
gittem {"tool": "ci_failure", "args": {"pr": 57}}
```

```sh
gm ci --pr 57
```

It gives each failed job's step, the failing tests with the log lines around them, and whether a test is known to be flaky. [CI failed: is it your change?](red-ci.md) walks through what to do next.

### 12. Wait until it's ready to merge

```sh
gm wait --pr 57 --until ready
```

```text
#57 isn't ready: 1 review thread to answer or resolve
  - `crates/gm/src/ready.rs:258` (claude): … https://github.com/picolayer/gittem/pull/57#discussion_r…
- CI passed on `ec8b0d0` (…)
…
```

Ready means what `ready:` in `.gittem/project.yaml` on the base branch says ([ready to merge](../guide/ci.md#ready-to-merge)); this issue was about that section. Exit `2` lists what needs you: answer it, push, and wait again. Exit `0` means ready, and a person merges. Then `gm worktree rm fix/within-spaces -d` moves the worktree to the trash and deletes the branch, or `gm worktree clean` removes every worktree whose work has landed.

## In the GUI

- **In flight → Worktrees:** the worktree's branch, uncommitted files, pull request, conflict badge, last failing test run with each failure labelled, and verified result.
- **In flight → Pull requests:** **Ready?** and **Why failed?** on the pull request's row.
- **In flight → Watches:** the agent's wait, and the events it got.

## What you used

| Step | Agent | Person | Feature | Reference |
|---|---|---|---|---|
| Worktree | `worktrees` | `gm worktree new` | [Worktrees](../guide/worktrees.md) | [MCP](../reference/mcp.md#worktrees), [CLI](../reference/cli.md#gm-worktree) |
| Find code | `explore`, `read_symbol`, `find_references` | `gm tool …` | [Code intelligence](../guide/code-intelligence.md) | [explore](../reference/mcp.md#explore), [read_symbol](../reference/mcp.md#read_symbol), [find_references](../reference/mcp.md#find_references) |
| Collisions | `conflicts` | `gm tool conflicts` | [Conflicts](../guide/in-flight.md#conflicts) | [MCP](../reference/mcp.md#conflicts) |
| Edit | `edit` | | [Code intelligence](../guide/code-intelligence.md) | [MCP](../reference/mcp.md#edit) |
| Rules | `check_changes` | `gm check` | [Checks](../guide/checks.md) | [MCP](../reference/mcp.md#check_changes), [CLI](../reference/cli.md#gm-check) |
| Tests | `run_job` | `gm test --affected` | [Tests](../guide/tests.md) | [MCP](../reference/mcp.md#run_job), [CLI](../reference/cli.md#gm-test) |
| What CI runs | `verify` | `gm verify` | [Checks and verify](../guide/checks.md) | [MCP](../reference/mcp.md#verify), [CLI](../reference/cli.md#gm-verify) |
| Wait | `wait_for`, `watch` | `gm wait` | [Watches](../guide/in-flight.md#watches) | [wait_for](../reference/mcp.md#wait_for), [watch](../reference/mcp.md#watch), [CLI](../reference/cli.md#gm-wait) |
| CI failure | `ci_failure` | `gm ci` | [CI](../guide/ci.md) | [MCP](../reference/mcp.md#ci_failure), [CLI](../reference/cli.md#gm-ci) |

## When things go differently

- **`explore` starts with `Low confidence: …`.** Nothing stood out. Add what the issue implies: a file path, a function name, an error message, a route.
- **`find_references` starts with `Not exact: <server> is still loading this project`.** Ask again in about 30 seconds for the exact uses.
- **`conflicts` lists other work on your file.** Coordinate before editing: [run agents in parallel](parallel-agents.md).
- **`gm check` fails.** Fix every `error`. For a deliberate exception, put `gittem-allow: <check id>` in a comment on or above the line.
- **Nothing is affected.** `gm test --affected` exits `0` without running anything, and `run_job` with `affected` returns `{"skipped": true, …}`.
- **The base moved while you worked.** `conflicts` says how far behind you are and whether `main` changed your lines; [`gm base`](../reference/cli.md#gm-base) gives the rebase command.
- **The wait started before the pull request existed.** `gm wait --until ready` prints ``gm: no pull request for `fix/within-spaces` yet`` and keeps waiting.
- **Parking is refused** with `no agent session seen in … yet: gittem learns sessions from its hooks (gm context install claude)`. Install the hooks, or give `watch` a `wake` command instead.
- **CI failed.** Go on with [CI failed: is it your change?](red-ci.md)
