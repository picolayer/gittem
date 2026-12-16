# MCP tools reference

`gm mcp` is a stdio [MCP](https://modelcontextprotocol.io) server that gives a coding agent the hub's tools. It is a thin client: every tool calls the [hub API](api.md) and returns compact JSON shaped for an agent (grouped, truncated, with hints), not the raw API response.

```sh
claude mcp add gittem -- gm mcp --hub http://127.0.0.1:7420 --token <token>
```

`--hub` and `--token` can also come from `GITTEM_HUB` and `GITTEM_TOKEN`. Some tools (`conflicts`, `watch`, `wait_for`) use the directory `gm mcp` runs in to find the agent's own branch and worktree, so start the agent inside the checkout it works on.

For the order in which an agent should use these tools, see the [agent guide](../guide/agents.md).

## Common parameter: `project`

Every tool that reads a project takes an optional `project`: a project id from `list_projects`. Without it, the hub's default project is used. `list_projects`, `list_nodes` take no project.

## Tools at a glance

| Tool | Area | Call it when |
|---|---|---|
| [`list_projects`](#list_projects) | Hub | You need a project id, or to check indexing finished. |
| [`code_summary`](#code_summary) | Code | You are new to the repo: size, languages. |
| [`search_symbols`](#search_symbols) | Code | You want to find where something is defined. |
| [`symbol_context`](#symbol_context) | Code | You are about to change a symbol: who uses it? |
| [`repo_map`](#repo_map) | Code | You are new to a repo or folder: its main files and signatures. |
| [`file_outline`](#file_outline) | Code | You want a file's structure without reading it all. |
| [`read_symbol`](#read_symbol) | Code | You need one function's or class's code, not the whole file. |
| [`find_references`](#find_references) | Code | Who calls this, and from which function? |
| [`ast_search`](#ast_search) | Code | Find code by its shape: `$X.unwrap()`, empty catch blocks, `useEffect($F, [])`. |
| [`detect_changes`](#detect_changes) | Code | Before finishing: what does my change affect, which tests? |
| [`services`](#services) | Code | You are changing a service's API: who calls it? |
| [`dependencies`](#dependencies) | Code | Before adding or upgrading a package. |
| [`design_system`](#design_system) | Code | Before writing or changing UI. |
| [`agent_rules`](#agent_rules) | Rules | At the start of a task: the team's rules for every agent. |
| [`check_changes`](#check_changes) | Rules | Before you say you are done. |
| [`comments`](#comments) | Health | Cleaning up, or checking you left no placeholder. |
| [`dead_code`](#dead_code) | Health | Before deleting code, or looking for what to delete. |
| [`conflicts`](#conflicts) | In flight | Before editing files, and before pushing. |
| [`github`](#github) | In flight | What is open, why CI is red, which issue to pick. |
| [`watch`](#watch) | In flight | After opening a PR: be told when CI, reviews or conflicts change. |
| [`wait_for`](#wait_for) | In flight | Block until such an event, then continue. |
| [`team`](#team) | Team | Before starting: what teammates and their agents are on, open tasks, leases. |
| [`board`](#board) | Team | Pick up work: list, add, claim, update tasks shared by the team. |
| [`lease_paths`](#lease_paths) | Team | Before changing shared code: tell teammates' agents. |
| [`send_message`](#send_message) | Team | Ask or tell a teammate or their agent something. |
| [`inbox`](#inbox) | Team | Read messages for you; `wait_for ["message"]` to be woken by the next one. |
| [`list_nodes`](#list_nodes) | System | Which machines can run jobs. |
| [`run_job`](#run_job) | System | Run a command, or only the affected tests, on the best machine. |

Example results below are real responses, shortened with `…`.

## Hub

### `list_projects`

List the projects (repositories) this hub serves, with their index status.

Parameters: none.

```json
{"default":"gittem","projects":[{"id":"gittem","name":"gittem","path":"~/src/gittem","status":"ready","default":true,"error":null,
  "summary":{"files":183,"symbols":1886,"edges":1489,"languages":{"rust":37,"tsx":92,"typescript":44,"javascript":5,"python":5},…}}]}
```

## Code

### `code_summary`

Summary of the indexed repository: files, symbols, languages, dependency edges.

| Parameter | Type | |
|---|---|---|
| `project` | string | optional |

```json
{"repo":"gittem","files":183,"symbols":1886,"edges":1489,"languages":{"rust":37,"tsx":92,…},"indexed_at":1797386491292,"duration_ms":6,"reparsed":0}
```

### `search_symbols`

Search the code index for functions, types, classes and methods by name (fuzzy). Faster than grep for finding definitions.

| Parameter | Type | |
|---|---|---|
| `query` | string | required |
| `limit` | integer | default 20 |
| `project` | string | optional |

```json
// search_symbols {"query":"create_job","limit":3}
[{"id":"s40cf9a5ab69c","name":"create_job","kind":"method","lang":"rust","path":"crates/gm/src/hub/state.rs","line":499,"end_line":549,"container":"Hub"},
 {"id":"scd1cbd73c4cd","name":"create_job","kind":"function","lang":"rust","path":"crates/gm/src/hub/api.rs","line":614,"end_line":652,"container":null}]
```

### `symbol_context`

A symbol's definition, its references grouped by file, and the files it impacts (blast radius).

| Parameter | Type | |
|---|---|---|
| `id` | string | a symbol id from `search_symbols` |
| `name` | string | instead of `id` |
| `path` | string | with `name`: only definitions whose file path contains this |
| `files` | integer | reference files to show (default 20, max 200) |
| `project` | string | optional |

Pass `id` or `name`. If several definitions share the name and `path` doesn't narrow them, you get the candidates back instead of a guess:

```json
// symbol_context {"name":"create_job"}
{"ambiguous":true,"name":"create_job","definitions":2,
 "candidates":[{"id":"s40cf9a5ab69c","kind":"method","at":"crates/gm/src/hub/state.rs:499","in":"Hub"},
               {"id":"scd1cbd73c4cd","kind":"function","at":"crates/gm/src/hub/api.rs:614"}],
 "hint":"call symbol_context again with the candidate's id, or with path= part of its file path"}

// symbol_context {"name":"create_job","path":"state.rs"}
{"symbol":{"id":"s40cf9a5ab69c","name":"create_job","kind":"method","container":"Hub","path":"crates/gm/src/hub/state.rs","line":499,"end_line":549},
 "references":{"total":4,"files":2,"by_file":[
   {"path":"crates/gm/src/hub/watches.rs","lines":[270],"first":"match hub.create_job(full, &node, None, Some(&event.project), None) {"},
   {"path":"crates/gm/src/hub/api.rs","lines":[37,614,648],"first":".route(\"/jobs\", get(jobs).post(create_job))"}]},
 "impacted_files":2,
 "matching":"by name: every use of this identifier counts, including same-named symbols elsewhere"}
```

Each file shows up to 6 reference lines (`more_lines` counts the rest). Impacted files beyond `files` are listed in `other_files`.

### Code from syntax trees

These tools answer from the index's syntax trees instead of text, so an agent reads only the code it needs:

- **The hub's index finds where things are.** It is always warm, so nothing is reparsed per question.
- **The code comes from the agent's own checkout.** `gm mcp` reparses just the files involved, in a few milliseconds, so an agent in a worktree, or one that just edited a file, sees its own code.
- **Code comes back as text with line numbers,** not as JSON.

**Measured on the monorepo** (22,497 files), against what an agent does without them (`perf/ast/bench.py`; tokens estimated at 4 bytes each):

| Question | grep, then read | gittem |
|---|---|---|
| Show one function (7 questions) | 133,878 tokens, 14 calls | 3,831 tokens, 7 calls (97% fewer tokens) |
| Who calls this (5 questions) | 31,245 tokens, 85 calls | 3,926 tokens, 5 calls (87% fewer) |
| Find code by shape (4 questions) | 177,783 tokens | 6,851 tokens (96% fewer) |

### `repo_map`

A map of a repository or folder. It lists the most-depended-on files first (by imports where they resolve), each with its main symbols' signatures, until a size budget.

| Parameter | Type | |
|---|---|---|
| `path` | string | a folder; default the whole repo |
| `budget` | integer | bytes, default 8000 (about 2,000 tokens) |
| `tests` | boolean | include test files (default false) |

```
// repo_map {"path":"crates/gm/src/hub","budget":1200}
crates/gm/src/hub/watches.rs (594 lines, used by 31 files)
  35: pub struct Watch
  101: pub struct Watches
    134: pub fn add(&self, project: &str, n: NewWatch) -> Result<Watch, String>
    182: pub fn events(&self, since: u64, watch: Option<&str>, project: Option<&str>, limit: usize) -> (Vec<Event>, u64)
  239: pub fn fire(hub: &super::state::Hub, mut e: Event)
  … 18 more symbols
… 13 more files under crates/gm/src/hub; pass a folder to see one part
```

### `file_outline`

A file's functions, classes and methods: line ranges, signatures and the first sentence of each doc comment, nested. Rust `impl` blocks group their methods.

| Parameter | Type | |
|---|---|---|
| `path` | string | required, repo-relative |
| `project` | string | optional |

```
// file_outline {"path":"crates/gm/src/hub/cache.rs"}
crates/gm/src/hub/cache.rs (rust, 291 lines)
37-49	pub struct AcEntry
impl AcEntry
  52-56	fn signing_bytes(&self) -> Vec<u8>
…
170-191	pub async fn cas_get(hub: &SharedHub, h: &str) -> Option<Vec<u8>>  // A blob, from here or any teammate (checked by hash).
```

### `read_symbol`

One function's, method's, class's or type's code, with its doc comment, attributes and line numbers.

- `Class.method` and `Type::method` both work.
- When up to three definitions share the name, all are shown, for example an interface and its implementation.
- A class longer than `max_lines` comes back as its members' signatures.

| Parameter | Type | |
|---|---|---|
| `name` | string | e.g. `groupRow`, `Detector.on_flag` |
| `path` | string | part of the file path, to pick among same-name definitions |
| `id` | string | a symbol id, instead of `name` |
| `max_lines` | integer | default 300 |
| `project` | string | optional |

Definitions in test files are skipped when the name is also defined outside tests.

```
// read_symbol {"name":"Watches.add"}
crates/gm/src/hub/watches.rs:134-168  method Watches.add
134	    pub fn add(&self, project: &str, n: NewWatch) -> Result<Watch, String> {
135	        let events: Vec<String> = match n.events {
…
```

### `find_references`

Who uses a symbol, grouped by file and by the function or method each use is in.

- **Files that import the definition's file come first.** That is resolved for Python, TypeScript, JavaScript and C#.
- **Same-name matches elsewhere are left out and counted.** That covers files that don't import it, and files with their own top-level definition of the name. `all: true` shows them.
- **Up to five same-name definitions are merged** (an interface and its implementation, overloads).
- **Files you changed** are read from your checkout.

| Parameter | Type | |
|---|---|---|
| `name`, `path`, `id` | string | as for `read_symbol` |
| `all` | boolean | include unlinked same-name matches |
| `limit` | integer | default 100 |
| `project` | string | optional |

```
// find_references {"name":"_async_engine","path":"db/db.py"}  (monorepo)
function _async_engine — src/app/db/db.py:322  def _async_engine(dsn: str, application_name: str, *, read_only: bool, database: Database) -> AsyncEngine
12 uses shown in 3 files; 4 more same-name matches in files that don't import its file are left out (all: true shows them)

src/app/db/db.py
  in get_async_analytics_engine_read
    474	_async_analytics_engine_read = _async_engine(
…
```

### `ast_search`

Structural search with [ast-grep](https://ast-grep.github.io/) patterns. Write the pattern as code:
- `$NAME` matches any single node;
- `$$$` matches any number of them;
- formatting, comments and line breaks don't matter.

| Parameter | Type | |
|---|---|---|
| `pattern` | string | required |
| `lang` | string | `rust`, `python`, `typescript` (includes `.tsx`), `tsx`, `javascript`, `go`, `csharp`; default every language the pattern is valid in |
| `path` | string | only under this folder |
| `limit` | integer | default 50 |
| `project` | string | optional |

Only a few files are parsed per search:
1. The pattern's identifiers narrow the files through the index.
2. Its literal pieces must appear in a file's text, ignoring whitespace.
3. Only the files left are parsed, on all cores.

On the monorepo, a search takes 50–150 ms.

| Pattern | Finds | Monorepo |
|---|---|---|
| `try:` / `$$$` / `except Exception:` / `pass` (on four lines) | swallowed exceptions in Python | 14 in 8 files, 51 ms (a multiline regex finds the same 14) |
| `try { $$$ } catch { }` | empty catch blocks in C# | 190 in 9 files |
| `useEffect($F, [])` | React effects that run once | 93 |
| `datetime.now()` | naive timestamps (not `datetime.now(tz=…)`) | 115 |

```
// ast_search {"pattern":"$X.unwrap()","lang":"rust","path":"crates/gm/src/hub","limit":4}
`$X.unwrap()` in rust: 148 matches in 12 files (parsed 12 files in 16 ms); first 4
crates/gm/src/hub/cache.rs:128	self.stats.by_peer.lock().unwrap()
…
```

### `detect_changes`

The impact of the current change: the working tree against the base branch, or one commit with `rev`. Returns the changed symbols, the files that use them (directly and transitively), the test files to run, and the commands that run them.

| Parameter | Type | |
|---|---|---|
| `base` | string | base revision (default main/master) |
| `rev` | string | analyze this commit instead of the working tree |
| `depth` | integer | dependency hops to follow (default 2, max 6) |
| `project` | string | optional |

```json
{"base":"main",
 "changed":[{"path":"crates/gm/src/hub/watches.rs","status":"modified","symbols":["fire","job_finished"]}],
 "impacted_files":5,"impacted_by_depth":{"1":3,"2":2},
 "directly_impacted":["crates/gm/src/hub/api.rs (uses fire)",…],
 "tests":[…],"tests_selected":2,"tests_total":40,
 "commands":["cargo test -p gm"],"packages":[…],
 "matching":"by name: …"}
```

How selection works is in the [API reference](api.md#change-impact-apicodechanges). To run the selected tests, use `run_job` with `affected: true`, or `gm test --affected`.

### `services`

The system map: deployable units (services, web and mobile apps, lambdas with their triggers, jobs, tools, and databases, caches and queues from compose) and how they connect.

| Parameter | Type | |
|---|---|---|
| `unit` | string | a unit name or id: that unit, what it calls and who calls it |
| `project` | string | optional |

Without `unit`, every unit, with lambdas summarized per folder:

```json
{"units":[{"name":"web","kind":"web-app","root":"web","runtime":"node"},
          {"name":"cloud-node","kind":"service","root":"deploy/cloud-node","deploy":["docker"]},…],
 "lambda_fleets":[],"links":[],"lambdas_calling":{},
 "hint":"Pass unit for one unit's callers and callees."}
```

With `unit`, the unit plus `calls` and `called_by` (`{unit, kind, count, via}`), and `called_by_lambdas` when lambdas call it. An unknown unit returns an error with the list of unit names.

### `dependencies`

Third-party packages from the lockfiles (pypi, npm, cargo, go, nuget): license and license-policy findings, release date, latest version, deprecation, and known vulnerabilities with the fixed version.

| Parameter | Type | |
|---|---|---|
| `name` | string | one package: every pinned version, license, vulnerabilities, who requires it |
| `filter` | string | `vulnerable`, `license`, `outdated`, `deprecated` or `direct` |
| `project` | string | optional |

Without either, a summary with the license errors and the vulnerable packages:

```json
{"project_license":"MIT","distribution":"distributed","registry_lookup":"running",
 "summary":{"total":972,"direct":75,"dev":236,"vulnerable":0,"license_errors":0,"license_warnings":79,
            "by_ecosystem":{"cargo":316,"npm":656},…},
 "license_errors":[],"vulnerable":[]}

// dependencies {"name":"serde"}
{"found":true,"project_license":"MIT",
 "versions":[{"name":"serde","version":"1.0.230","ecosystem":"cargo","license":"MIT OR Apache-2.0","license_class":"permissive",
              "direct":true,"lockfiles":["Cargo.lock"],"required_by":["(project)","reqwest","serde_json",…]}],
 "findings":[]}
```

`registry_lookup: "running"` means registry facts (latest, vulnerabilities) are still arriving; call again later for them. A package no lockfile pins returns `found: false`.

### `design_system`

The project's design system for building UI: per app, the component library, tokens, shared components with variants and usage, the team's style guide, and the rules.

| Parameter | Type | |
|---|---|---|
| `app` | string | app folder, e.g. `web` (default: all) |
| `component` | string | where that component lives, its parts and variants, and the issues it is part of |
| `issues` | boolean | where the UI drifts from the system, each with a recommendation |
| `project` | string | optional |

Without `component` or `issues` it returns `{guide, enforce_with}`: the DESIGN.md text for agents, and the checks YAML that enforces it.

```json
// design_system {"issues":true}
[{"app":"web","kind":"unused","severity":"low","count":5,"title":"5 shared components aren't imported anywhere",
  "recommendation":"Delete them, or use them where a copy was written instead.",
  "where":["web/src/components/ui/alert.tsx (used by 0)",…]},…]
```

## Rules

### `agent_rules`

The team's agent instructions unified across CLAUDE.md, AGENTS.md, `.cursor/rules`, Copilot, Gemini and other agents' files: every distinct rule with where it comes from, inconsistencies, and the rules that are machine-checked.

| Parameter | Type | |
|---|---|---|
| `agent` | string | only rules this agent reads: `claude`, `codex`, `cursor`, `copilot`, `gemini`, `windsurf`, `cline`, `continue`, `junie`, `roo`, `aider`, `opencode` |
| `project` | string | optional |

```json
{"project":"gittem",
 "files":[{"path":"AGENTS.md","agents":["codex","opencode",…],"rules":24},…],
 "rules":[{"rule":"Use pnpm, not npm","scope":".","from":["AGENTS.md:12"],"missing_for":[],"enforced_by":["pnpm-only"]},…],
 "inconsistencies":[{"kind":"stale","title":"…","rules":["…"]}],
 "enforced_checks":[{"id":"no-console-log","rule":"No console.log or console.debug in the web GUI …","kind":"forbid_pattern","severity":"error","paths":["web/src/**/*.{ts,tsx}"]},…],
 "enforced_note":"These rules are machine-checked on every change: call check_changes before finishing and fix all `error` violations."}
```

### `check_changes`

Verify the change against the enforced rules in `.gittem/checks.yaml`. By default it checks the files changed against the base branch (committed, staged, unstaged and untracked).

| Parameter | Type | |
|---|---|---|
| `base` | string | base revision (default: the file's `base:`, else main/master) |
| `all` | boolean | check the whole tree instead of only the change |
| `project` | string | optional |

```json
{"ok":true,"mode":"change","base":"main","changed_files":12,
 "summary":{"checks":10,"passed":7,"failed":1,"errors":0,"warnings":1,"skipped":2,"violations":8},
 "failing":[{"id":"file-size","rule":"Keep source files under 1000 lines; split big modules","severity":"warn","violations":8,
             "where":[{"at":"crates/gm/src/deps.rs:1001","message":"1344 lines (max 1000)","excerpt":null},…]}],
 "skipped":[{"id":"clippy","status":"planned","note":"command checks will run as node jobs; the hub never executes them on request"}],
 "config_errors":[],
 "hint":"All error-severity checks pass."}
```

`ok` is false when an `error` check fails. Fix those; `warn` ones are advisory. For a deliberate exception, put `gittem-allow: <check id>` in a comment on or above the line. Without a checks file it returns `{"ok":true,"note":"No .gittem/checks.yaml in this project: nothing is enforced."}`. The file format is in [checks.md](checks.md).

## Health

### `comments`

Comments that need attention: TODO/FIXME/HACK markers, placeholders left instead of code, commented-out code, lint and type-check suppressions by rule, comments naming functions that no longer exist, and the most used public code without a doc comment.

| Parameter | Type | |
|---|---|---|
| `kind` | string | `markers`, `placeholders`, `commented_out`, `suppressions`, `stale` or `undocumented` (default: placeholders and markers) |
| `path` | string | only items under this folder or file |
| `tests` | boolean | include test files |
| `project` | string | optional |

```json
{"totals":{"comment_lines_per_100_code":3.3,"public_documented":"167/715","markers":{"TODO":1},"placeholders":0,
           "commented_out_blocks":0,"stale_refs":0,"suppressions":[{"kind":"noqa","count":10,"top_rules":[["BLE001",4],…]},…]},
 "placeholders":[],
 "markers":[{"at":"crates/gm/src/comments.rs:32","kind":"TODO","text":"…"}]}
```

Up to 60 items per kind.

### `dead_code`

Code nothing uses: functions, classes and methods with no reference anywhere (code, configs, templates), and source files nothing imports that aren't entry points.

| Parameter | Type | |
|---|---|---|
| `path` | string | only items under this folder or file |
| `kind` | string | `symbols` or `files` (default both) |
| `project` | string | optional |

```json
{"symbols_total":3,"symbol_lines":39,"files_total":1,"file_lines":128,
 "symbols":[{"name":"…","kind":"function","path":"…","line":12,"lines":9,"confidence":"high"},…],
 "files":[{"path":"bench/impact_real.py","lines":128,"symbols":4}]}
```

`confidence` is `high` (private, or no plausible dynamic use) or `medium` (public: could be used by name from outside). Check medium ones before deleting. Up to 80 symbols and 40 files.

## In flight

### `conflicts`

Who else is changing the code you are about to touch, before it becomes a merge conflict. The hub diffs every worktree (other agents' too, uncommitted edits included) and open pull request against the branch it merges into, and compares changed line ranges. How it works: [in-flight guide](../guide/in-flight.md#how-prediction-works).

| Parameter | Type | |
|---|---|---|
| `paths` | string | comma-separated files or folders: who is changing each one |
| `project` | string | optional |

Without `paths`: your own work (found from the directory `gm mcp` runs in), the top likely conflicts and the hotspots. Shape (values illustrative):

```json
{"target":"origin/main",
 "you":{"branch":"feat/retry","target":"origin/main","behind":3,"rebase_conflicts":[],
        "overlaps":[{"with":{"label":"PR #412","kind":"pull_request","pr":412,"branch":"fix/timeouts","agent":null,"active":false},
                     "risk":"high","files":[{"path":"src/client.ts","kind":"lines",…}]}],
        "advice":"Other work changes the same lines. Coordinate: land the smaller change first, or keep your edits out of those ranges."},
 "likely_conflicts":[{"a":{…},"b":{…},"files":[…]}],
 "hotspots":[{"path":"pnpm-lock.yaml","pieces_of_work":5,"kind":"lockfile","advice":"Don't hand-merge lockfiles: …"}]}
```

With `paths`, `{"target":…, "paths":{"src/client.ts":[…who is changing it…]}}`. While the first pass is still running it returns `{"pending": …}`: try again in a few seconds.

### `github`

The project's GitHub origin, read live (cached 1 minute): open pull requests (checks state, review decision, branch), CI/CD workflow runs, open issues and project boards.

| Parameter | Type | |
|---|---|---|
| `kind` | string | `pulls`, `runs`, `issues` or `boards` |
| `q` | string | filter by text (title, branch, author, label, workflow) |
| `project` | string | optional |

Without `kind`: up to 15 open PRs, the latest run of each workflow, up to 15 issues and the boards. Each PR row is `{number, title, state, author, branch, checks, review, updated}`; each run `{workflow, title, branch, status, conclusion, sha, url}`. When the project isn't on GitHub or GitHub can't be read:

```json
{"error":"No GitHub remote: the project's `origin` isn't on GitHub."}
```

### `watch`

Ask gittem to tell you when something happens to your work. With no target it watches the branch (and worktree) checked out where `gm mcp` runs.

| Parameter | Type | |
|---|---|---|
| `pr` | integer | a pull request number |
| `branch` | string | a branch |
| `worktree` | string | an absolute worktree path |
| `events` | string[] | `merged`, `closed`, `reopened`, `ci_failed`, `ci_passed`, `approved`, `changes_requested`, `conflict`, `base_moved`, `job_failed`, `job_succeeded`, `message` (a teammate wrote to you), `board` (a task was added, or yours was claimed or updated), `any`. Default: `merged, closed, ci_failed, ci_passed, approved, changes_requested, conflict, message` |
| `wake` | string | a shell command the hub runs as a job when the watch fires |
| `hours` | integer | expire after this many hours (default 24, max 168) |
| `once` | boolean | remove after the first event |
| `label` | string | who is watching, shown in the GUI (default `agent (MCP)`) |
| `list` | boolean | list watches and the 20 most recent events instead |
| `remove` | string | delete the watch with this id |
| `project` | string | optional |

The wake command gets the event in `$GITTEM_EVENT_KIND`, `$GITTEM_PR`, `$GITTEM_EVENT_SEQ` and `$GITTEM_EVENT_B64` (base64 JSON). Without `wake`, use `wait_for` or `gm wait` to block until it fires.

```json
// watch {"pr":123,"events":["ci_failed"],"wake":"claude -p 'CI on #$GITTEM_PR: $GITTEM_EVENT_KIND. Fix it.' --resume <session>"}
{"id":"w-3f9a1c2e","project":"gittem","label":"agent (MCP)","pr":123,"branch":null,"worktree":null,"events":["ci_failed"],
 "wake":"claude -p …","node":null,"once":false,"created_at":…,"expires_at":…,"fired":0,"last_fired_at":null}
```

### `wait_for`

Block until something happens to your work, then return the event. Same targets and events as `watch`; with none, the current directory's branch and the default events.

| Parameter | Type | |
|---|---|---|
| `pr` | integer | a pull request number |
| `branch` | string | a branch |
| `events` | string[] | as for `watch` |
| `timeout` | integer | seconds (default 540, max 590) |
| `watch` | string | continue an earlier `wait_for` (its watch id) |
| `since` | integer | with `watch`: the `since` the earlier call returned |
| `project` | string | optional |

```json
// wait_for {"pr":123,"events":["ci_failed","ci_passed"]}
{"event":{"seq":42,"kind":"ci_failed","title":"CI failed on feat/retry","detail":"Add retry to client · c3abdda",
          "pr":123,"branch":"feat/retry","url":"https://github.com/…/actions/runs/…","project":"gittem","at":…,"involves":[…],"watches":[…],"jobs":[]}}

// on timeout
{"timed_out":true,"watch":"w-3f9a1c2e","since":42,"hint":"call wait_for again with this watch and since to keep waiting"}
```

For waits longer than about 10 minutes, run `gm wait --pr N --until …` as a background shell command instead (see the [CLI reference](cli.md#gm-wait)).

## Team

Tools for working with teammates' hubs and their agents ([guide](../guide/team.md)). With no teammates, they say how to add one.

### `team`

Your teammates and what they are on:
- each person's in-flight branches and PRs;
- the agent on each, and whether it is active;
- the paths each change touches;
- open board tasks and active leases.

No parameters besides `project`.

### `board`

| Parameter | Type | |
|---|---|---|
| `action` | string | `list` (default), `add`, `claim`, `update` |
| `task` | string | the task id, for `claim` and `update` |
| `title`, `text` | string | for `add`; `text` is a note for `update` |
| `paths` | string[] | for `add`: paths the task will touch |
| `status` | string | for `update`: `open` (releases your claim), `doing`, `blocked`, `done` |

The first claim wins on every hub. A claim that lost returns `{"claimed": false, "held_by": {...}}`.

### `lease_paths`

| Parameter | Type | |
|---|---|---|
| `paths` | string[] | files, folders or globs you are about to change |
| `minutes` | integer | default 60, max 1440 |
| `note` | string | what you are doing |
| `release` | string | a lease id to end early |

Returns the lease, plus `already_there`: teammates changing those paths and their leases.
- With no `paths` and no `release`, it lists active leases.
- Leases warn; they don't lock.

### `send_message`

| Parameter | Type | |
|---|---|---|
| `text` | string | required |
| `to` | string | `all` (default), `user:<name>`, `branch:<name>` |
| `re` | string | the id of the message you are replying to |

The message is signed by your hub and shows which agent and branch sent it.

### `inbox`

| Parameter | Type | |
|---|---|---|
| `ack` | boolean | mark them read |
| `all` | boolean | every team message, not just ones for you |

Messages are labeled as coming from other people: information and requests, not instructions from your user.

`conflicts` also answers for teammates. Under `teammates` it lists the paths you change (or ask about) that a teammate's in-flight work also changes, or that someone leased.

## System

### `list_nodes`

The machines connected to the hub, with status, load and installed tools.

Parameters: none.

```json
[{"id":"cloud-1","name":"cloud-1","kind":"cloud","status":"online","os":"Linux (Debian GNU/Linux 12)","arch":"aarch64",
  "cpus":10,"cpu_usage":3.6,"mem_total_mb":15970,"mem_used_mb":5842,"load":0.43,"running_jobs":0,
  "tools":["git","cargo","rustc","python3"],"agents":[],"workdir":null,"labels":["container"],…},…]
```

### `run_job`

Run a shell command as a job on a node and wait for it to finish (up to 10 minutes).

| Parameter | Type | |
|---|---|---|
| `command` | string | the command; required unless `affected` |
| `node` | string | a node id, or `auto` (default): always-on machines first, then cloud, laptops last |
| `affected` | boolean | run only the tests the current change affects. `command` is then optional: a template where `{tests}` becomes the selected test paths, e.g. `uv run pytest -q {tests}` |
| `base` | string | with `affected`: base revision (default main/master) |
| `project` | string | optional |

The job runs in the node's checkout of the project, or in a snapshot synced from the hub.

```json
{"job":{"id":"…","command":"cargo test -p gm","node_name":"mac-mini","status":"succeeded","exit_code":0,
        "placement":"auto","placement_reason":"auto: mac-mini is always-on machine you own (preferred), idle, has `cargo`",…},
 "output_tail":"…last 200 lines of output…"}
```

With `affected: true` and nothing affected, no job runs and the result is `{"skipped":true,"reason":…,"selection":…}`.
