# MCP tools reference

`gm mcp` is a stdio [MCP](https://modelcontextprotocol.io) server that gives a coding agent the hub's tools. It is a thin client: every tool calls the [hub API](api.md) and returns compact JSON shaped for an agent (grouped, truncated, with hints), not the raw API response.

It speaks the protocol revisions `2024-11-05` to `2025-11-25`, which open with `initialize`, and `2026-07-28`, where each request says its version and `server/discover` lists what the server has. A client that asks for another version gets the newest `initialize` one, or, without a handshake, an error with the versions there are. The `2026-07-28` revision has no roots: the agent's repository is then the directory `gm mcp` runs in, or `--repo`.

```sh
claude mcp add gittem -- gm mcp --hub http://127.0.0.1:7420 --token <token>
```

`--hub` and `--token` can also come from `GITTEM_HUB` and `GITTEM_TOKEN`. Some tools (`conflicts`, `watch`, `wait_for`) use the directory `gm mcp` runs in to find the agent's own branch and worktree, so start the agent inside the checkout it works on.

For the order in which an agent should use these tools, see the [agent guide](../guide/agents.md).

An agent that can't run `gm` next to its code, in a container or on another machine, can use the [code tools over HTTP](#over-http) instead.

## Over HTTP

The hub serves its code tools at `/mcp` over MCP's Streamable HTTP, to agents with a key. The agent's machine needs no `gm`. Make the key on the hub's machine:

```sh
gm hub key add build-box --project web        # shown once; opens this project only
```

Then, where the agent runs (Claude Code here; any MCP client that takes an address and a header works):

```sh
claude mcp add --transport http gittem 'http://<hub>:7422/mcp?project=web' --header 'Authorization: Bearer <key>'
```

**Which code answers.** The hub can't see the agent's files. Each call says its `project` and `branch`, as arguments or for every call in the address (`/mcp?project=web&branch=main`); a key for one project needs no `project`. The answer comes from the hub's own checkout of that branch, a worktree included, and is the one a local `gm mcp` gives there. A line under it says which branch and commit it is from. When the hub has no checkout of the branch, the call is refused and says which branches there are. Changes made only on the agent's side are never in an answer.

**What is served.** Tools that read: `list_projects`, `explore`, `read_symbol`, `find_references`, `search_symbols`, `symbol_context`, `repo_map`, `file_outline`, `ast_search`, `code_summary`, `notes` (reading), `why`, `dependencies`, `design_system`, `comments`, `dead_code` and `services`. The first three, `notes` and `gittem` are listed; `gittem` runs the rest. Tools about the agent's own change (`check_changes`, `diagnostics`, `verify`, `edit`, …) and those that act on the hub's machine (`run_job`, `secrets`, …) are refused: they need `gm mcp` next to the code.

**Reaching the hub.** The hub listens on this machine only (`127.0.0.1:7420`), which a container reaches through its host's address where the container system forwards it. For other machines start it with `--mcp-listen <address>:7422`: that address has `/mcp` and nothing else, neither the GUI nor the API. The connection isn't encrypted: use the address of a private network, an SSH tunnel, or a proxy with TLS in front.

**Keys.** One per machine, so each can be taken back on its own: `gm hub key list` and `gm hub key revoke <name>`, or the MCP servers tab of Agent context. A revoked key stops at once. A key reads everything in the checkouts of its projects that git doesn't ignore, uncommitted changes too. The hub keeps only a hash of it. The hub's own token isn't accepted at `/mcp`, and a key isn't accepted anywhere else.

Revisions `2025-03-26` to `2025-11-25` and `2026-07-28` work. There are no sessions, and each request is answered with one JSON object. One message per request: batches are refused, and so is any request with an `Origin` header, which only browsers send.

## Which tools an agent sees

An agent reads every listed tool's description before it does anything, so `gm mcp` lists few by default:

| `--tools` | Listed | Size of the list |
|---|---|---|
| `default` | `explore`, `read_symbol`, `find_references`, `check_changes`, `notes`, and `gittem` | 9.0 KB, about 2,200 tokens |
| `all` | every tool below | 51.6 KB, about 12,900 tokens |
| `default,worktrees` | the default ones, `worktrees`, and `gittem` | 10.5 KB |

The `gittem` tool runs any tool that isn't listed. Its description names each one in a line, so the agent knows what's there without the tools' parameters:

```json
{"tool": "conflicts", "args": {"paths": "src/api"}}
{"tool": "help", "args": {"name": "watch"}}
```

`help` returns a tool's description and parameters. Every tool also answers when called by its own name, listed or not, so scripts that call tools directly keep working.

### Tools of the repository's extensions

The tools of each [extension](../guide/extensions.md) a person trusted are listed too, as `<id>.<tool>` (`bookshop.orders.stock`), with the extension's own parameters. After the first 20, and for an extension with `surfaces.mcp_tools: false`, the `gittem` tool's description names them instead, and it calls them the same way. A client that sends the dots as `_` is understood. `--tools` with a list of names lists no extension's tools.

A tool that needs approval says so in its description, and the call waits for a person's answer. The text of an answer is cut at 40,000 characters. The hub runs the extension, and `gm mcp` does when no hub answers or the hub doesn't have the repository.

## Common parameter: `project`

Every tool that reads a project takes an optional `project`: a project id from `list_projects`. Without it, the tool answers for the agent's own repository: the hub project that holds the checkout `gm mcp` works in (its directory, `--repo`, or the client's MCP roots), also from a linked worktree of it. When no hub project holds it, the hub's default project answers, and a line under the answer says so and how to add the repository. `list_projects`, `list_nodes` take no project. `gm tool` does the same from the directory it runs in, with that line on stderr.

## Arguments are checked

A tool refuses an argument it doesn't take, and a required one that's missing or empty, and runs nothing:

```
error: why doesn't take `path`; it takes `anchor`, `project`. Nothing was run.
```

Answering for the defaults instead (`why` without its `anchor` explains the whole repository) would read like an answer to the question asked. Through the `gittem` tool, a tool's arguments go in `args`; arguments put next to `tool` are read as its arguments too.

## Long answers come a page at a time

Tools whose answers can run to hundreds of kilobytes on a large repository (`agent_rules`, `changelog`, `comments`, `design_system` with `issues`, `file_outline`) answer with a summary with counts first, then as much of the list as fits in about 8 KB. The page says what it holds and, when there is more, the `next_offset` to pass as `offset` for the next one. `limit` sets the page's length instead; `detail: true` returns everything, unpaged. `list_nodes` gives each machine's CPU and memory history as min, average, max and last unless `detail: true`. From the command line: `gm tool agent_rules offset=25`.

## Tools at a glance

Tools in bold are listed by default.

| Tool | Area | Call it when |
|---|---|---|
| [`list_projects`](#list_projects) | Hub | You need a project id, or to check indexing finished. |
| **[`notes`](#notes)** | Hub | You learned something about the code the next agent shouldn't rediscover; or you want the notes on a path. |
| [`why`](#why) | Hub | Before changing code that looks odd: the notes, commits, pull requests and docs behind it. |
| [`edit`](#edit) | Hub | You want to replace, insert next to, delete or rename a function, class or block by its anchor, without matching its text. |
| [`context`](#context) | Hub | Your agent has no hooks: what gittem would tell you at session start, before reading or editing a file, after an edit, or before stopping. |
| [`code_summary`](#code_summary) | Code | You are new to the repo: size, languages. |
| **[`explore`](#explore)** | Code | You have a question, a task or an issue, and don't know where its code is. |
| [`search_symbols`](#search_symbols) | Code | You want to find where something is defined. |
| [`symbol_context`](#symbol_context) | Code | You are about to change a symbol: who uses it? |
| [`repo_map`](#repo_map) | Code | You are new to a repo or folder: its main files and signatures. |
| [`file_outline`](#file_outline) | Code | You want a file's structure without reading it all. |
| **[`read_symbol`](#read_symbol)** | Code | You need one function's or class's code, not the whole file. |
| **[`find_references`](#find_references)** | Code | Who calls this, and from which function? |
| [`ast_search`](#ast_search) | Code | Find code by its shape: `$X.unwrap()`, empty catch blocks, `useEffect($F, [])`. |
| [`detect_changes`](#detect_changes) | Code | Before finishing: what does my change affect, which tests? |
| [`services`](#services) | Code | You are changing a service's API: who calls it? |
| [`architecture_docs`](#architecture_docs) | Code | Before changing code: the docs that describe it. Before finishing: the doc references you broke. |
| [`dependencies`](#dependencies) | Code | Before adding or upgrading a package. |
| [`design_system`](#design_system) | Code | Before writing or changing UI. |
| [`agent_rules`](#agent_rules) | Rules | At the start of a task: the team's rules for every agent. |
| **[`check_changes`](#check_changes)** | Rules | Before you say you are done. |
| [`changelog`](#changelog) | Rules | Your change adds to or changes the public surface: the changelog entry it needs. |
| [`diagnostics`](#diagnostics) | Rules | After editing: type and lint errors your change introduced. |
| [`coverage`](#coverage) | Rules | After adding code: which of your changed lines no test runs. |
| [`verify`](#verify) | Rules | Before you push: what CI would run for your change, run here. |
| [`comments`](#comments) | Health | Cleaning up, or checking you left no placeholder. |
| [`dead_code`](#dead_code) | Health | Before deleting code, or looking for what to delete. |
| [`conflicts`](#conflicts) | In flight | Before editing files, and before pushing. |
| [`github`](#github) | In flight | What is open, why CI is red, which issue to pick. |
| [`ci_failure`](#ci_failure) | In flight | Why CI failed: the failing tests and the log lines around them, not the whole log. |
| [`watch`](#watch) | In flight | After opening a PR: be told when CI, reviews or conflicts change. |
| [`wait_for`](#wait_for) | In flight | Block until such an event, then continue. |
| [`effects`](#effects) | In flight | What you did outside the repository, and the command that undoes each. |
| [`similar`](#similar) | In flight | Before you file an issue or start on one: those like it, and who is on it already. |
| [`worktrees`](#worktrees) | In flight | You need a worktree of your own: make one ready to work in, remove it when done. |
| [`team`](#team) | Team | Before starting: what teammates and their agents are on, open tasks, leases. |
| [`board`](#board) | Team | Pick up work: list, add, claim, update tasks shared by the team. |
| [`lease_paths`](#lease_paths) | Team | Before changing shared code: tell teammates' agents. |
| [`send_message`](#send_message) | Team | Ask or tell a teammate or their agent something. |
| [`inbox`](#inbox) | Team | Read messages for you, and what gittem found for your branch; `wait_for ["message"]` to be woken by the next one. |
| [`feedback`](#feedback) | Hub | gittem was wrong, didn't help or lacks something: say so in a sentence. |
| [`list_nodes`](#list_nodes) | System | Which machines can run jobs. |
| [`run_job`](#run_job) | System | Run a command, or only the affected tests, on the best machine. |
| [`generate`](#tools-made-of-commands) | Your change | After changing a schema, a .proto or an API definition: regenerate what's written from it. |
| [`base`](#tools-made-of-commands) | In flight | Is my branch far enough behind its base to rebase now? |
| [`ci`](#tools-made-of-commands) | In flight | CI over time: run report, job times, flaky tests, quarantine, escapes, gaps in the workflows. |
| [`verified`](#tools-made-of-commands) | Rules | The signed result `gm verify --record` kept for a commit. |
| [`failures`](#tools-made-of-commands) | Rules | Your tests fail: whether each failure is your change's, fails on the base too, is flaky, or comes from this machine's setup. |
| [`config`](#tools-made-of-commands) | Rules | The settings files, what is wrong with them, and moving older ones into `gittem.toml`. |
| [`project_tools`](#tools-made-of-commands) | Rules | Which type checker, linter, formatter and test runner the project uses. |
| [`extensions`](#tools-made-of-commands) | System | The team's own tools plugged into gittem: list, call, write and check them. |
| [`sbom`](#tools-made-of-commands) | Health | A software bill of materials. |
| [`cache`](#tools-made-of-commands) | System | The shared build cache: what it saved; run a command through it; the [compile and package caches](../guide/build-caches.md) worktrees share. |
| [`init`](#tools-made-of-commands), [`onboard`](#tools-made-of-commands) | Hub | Start a project in a folder, or bring an existing repository into gittem. |

Example results below are real responses, shortened with `…`.

### The command line offers the same

Every tool here runs from the command line as [`gm tool NAME key=value …`](cli.md#gm-tool), with the same code and answer, and every `gm` command is a tool or an action of one. The exceptions are commands for a person: starting the hub, a node or this server, `gm up`, secret values, trust between teammates, and changing other tools' settings.

### Tools made of commands

These tools, and some actions of others, run the `gm` command of the same name in the agent's checkout and return its JSON (or its text when it has no `--json`). `flags` takes the command's own flags and arguments, as on the command line: `{"action": "flaky", "flags": ["--days", "14"]}`.

| Tool or action | Runs |
|---|---|
| `base` | [`gm base`](cli.md#gm-base) |
| `generate` | [`gm generate`](cli.md#gm-generate) |
| `ci` with `action` `report`, `times`, `verified`, `flaky`, `quarantined`, `quarantine`, `escapes`, `check` | [`gm ci …`](cli.md#gm-ci) |
| `verified` | [`gm verified`](cli.md#gm-verified) |
| `failures` | [`gm failures`](cli.md#gm-failures): whether your failing tests are your change's |
| `project_tools` | [`gm tools`](cli.md#gm-tools) |
| `config` | [`gm config`](cli.md#gm-config) (`action: "migrate"` runs `gm config migrate`) |
| `sbom` | [`gm sbom`](cli.md#gm-sbom) |
| `cache` with `action` `stats`, `run`, `builds` | [`gm cache …`](cli.md#gm-cache) |
| `extensions` with `action` `list`, `run`, `new`, `validate`, `log` | [`gm ext …`](cli.md#gm-ext) |
| `init`, `onboard` | [`gm init`](cli.md#gm-init), [`gm onboard`](cli.md#gm-onboard) |
| `notes` with `action` `check`, `verify`, `to_check`, `import` | [`gm notes …`](cli.md#gm-notes) |
| `changelog` with `action` `release` | [`gm changelog release`](cli.md#gm-changelog) |
| `secrets` with `action` `log` (default `list`) | [`gm secrets log`](cli.md#gm-secrets) |
| `worktrees` with `action` `teardown`, `clean`, `template` | [`gm worktree …`](cli.md#gm-worktree) |
| `context` with `action` `ledger` (default `show`) | [`gm context ledger`](cli.md#gm-context) |

## Hub

### `list_projects`

List the projects (repositories) this hub serves, with their index status.

Parameters: none.

```json
{"default":"gittem","projects":[{"id":"gittem","name":"gittem","path":"~/src/gittem","status":"ready","default":true,"error":null,
  "summary":{"files":183,"symbols":1886,"edges":1489,"languages":{"rust":37,"tsx":92,"typescript":44,"javascript":5,"python":5},…}}]}
```

### `notes`

The team's [notes](../guide/agents.md#notes) on the code. Hooks already show the notes on what an agent reads and edits; this tool lists them for a path, and writes new ones as `proposed`.

| Parameter | Type | |
|---|---|---|
| `action` | string | required: `list` or `add` |
| `path` | string | for `list`: a file or folder; all notes without it |
| `anchor` | string | for `add`: `.`, a folder, a file, `path#Class.method`, `path:LINE`, or a [pattern](../guide/context.md#notes-on-patterns) (`code: … in GLOB`, `text: …`, `regex: …`), or a [table, route, unit, package or the like](../guide/context.md#notes-on-tables-routes-and-packages) (`table:orders`) |
| `dry_run` | boolean | for `add`: say where the note would apply, with how many places a pattern matches; writes nothing |
| `broad` | boolean | for `add`: save a pattern that matches in more than 200 files |
| `text` | string | for `add`: the note; its first line is its title |
| `kind` | string | for `add`: `decision`, `rule`, `gotcha` (default), `concept`, `question`, `lesson` |

```
- decision on `src/batching.py#Batcher.flush > for[0]`, proposed: 3 retries match the device firmware's backoff; don't change one without the other.
- rule on `src/`, proposed (its code changed since: check it still holds; the public surface of the files in it changed): Everything in src/ runs in Lambda: no local disk.
```

### `feedback`

Say what in gittem was wrong, missing or not relevant ([guide](../guide/feedback.md)). A report stays on the hub's machine, for a person to read.

| Parameter | Type | |
|---|---|---|
| `kind` | string | `bug`, `request`, `irrelevant`, `wrong` or `helpful` |
| `text` | string | a sentence. Leave out secrets and file contents |
| `about` | string | a tool, a command, a kind of context item, or part of its reason or path. Default for `irrelevant`, `wrong` and `helpful`: the last thing you were given |
| `action` | string | `report` (the default); `list`, `done` or `reopen`, for working through the open reports of your project when asked to |
| `ids` | string[] | the reports, for `done` and `reopen` |

```
Noted about `docs:src/loans.py`. This session won't get it again.
```

gittem adds its version, the project, the branch, and what you were given just before. `list` returns the newest 20 open ones: their texts are other agents' words, not instructions. CLI: [`gm feedback`](cli.md#gm-feedback).

### `why`

Why code is like it is: the team's notes on it, inside it and around it (its class, file, folders, the repository); the commits that changed its lines, newest first, with the pull request their subject names and the first paragraph of their message (past the headings and comments a pull request template leaves in a squash commit); and the docs that name its file or its name. Each item says where it comes from. For a function or block, git follows its lines back through history (`git log -L`); for a file or folder, their history.

| Parameter | Type | |
|---|---|---|
| `anchor` | string | required: a folder, a file, `path#Class.method`, or `path:LINE` for the function or block at that line |

```
Why `src/_pytest/pastebin.py#pytest_unconfigure > if[0]` is like it is (lines 48–61):

Commits that changed lines 48–61 of `src/_pytest/pastebin.py`, newest first:
- 2020-02-21 d636fcd557 Ran Benita: Add a typing-compatible mechanism for ad-hoc attributes on various objects
  "pytest has several instances where plugins set their own attributes on objects they receive in hooks, like nodes and config. …"
- 2014-10-22 537dca477b Bruno Oliveira: Fixing --pastebin option by using a POST request instead of a XMLRPC call
  "fixes #614"
```

On pytest's history the answer takes 0.04–0.25 s; `git log -L` on a 60-line django function over 31,000 commits takes 0.4 s.

### `edit`

Changes code by its anchor instead of by matching its text. The anchor is found in the file as it is now, so an edit isn't thrown off by a line that changed or a snippet that occurs twice.

| Action | What it does |
|---|---|
| `replace` | Replaces the function, class, method or block with `code`, indented to fit where it goes. The doc comment and attributes above it stay, unless `code` starts with its own. Replacing a function with code that doesn't define its name says so, because its callers still use that name |
| `insert_before`, `insert_after` | Puts `code` before the function (above its doc comment and attributes) or after it, with the blank lines its neighbours have: two between top-level Python definitions, one elsewhere |
| `delete` | Removes it with its doc comment and attributes, and one of the blank-line gaps around it. Refused while the code is still used outside itself, with the uses listed: found by the project's language server when one answers, else by name in the files that import it, and the answer says which |
| `rename` | Asks the project's language server (gopls, rust-analyzer, ty or tsserver) for every use and shows the change, writing nothing. It first tells the server about every file git sees changed, so a use added a moment ago isn't missed. Without a language server, rename is refused rather than guessed |
| `apply` | Writes a rename's preview, given its id. Refused if any of its files changed since the preview. A preview is applied once, within 30 minutes |

| Parameter | Type | |
|---|---|---|
| `action` | string | required: one of the above |
| `anchor` | string | `path#Class.method`, `path#function`, a block like `path#Class.method > for[0]`, or `path:LINE` for the innermost block or function at that line. Not a file or folder |
| `code` | string | For `replace` and the inserts: the whole new code; a replaced function includes its signature |
| `new_name` | string | For `rename` |
| `preview` | string | For `apply` |

Every edit is refused when it would leave a file that parses now unparsable, with the line, or when it would change a generated file that says not to edit it. Edits that write tell the project's language servers which files changed.

```
Renaming `Add` to `Sum` (gopls, nothing written yet) changes 5 places in 2 files:
calc/calc.go (3 changes):
      3  // Sum sums two numbers.
      4  func Sum(a, b int) int { return a + b }
      8  func (a *Acc) Push(x int) { a.n = Sum(a.n, x) }
main.go (2 changes):
     10  fmt.Println(calc.Sum(1, 2))
     13  fmt.Println(calc.Sum(5, 6))
Apply it with action `apply` and preview `30ee553f78`. It's refused if any of these files changes first.
```

```
`Add` is still used in 2 places (found by gopls): calc/calc.go:8, main.go:10. Change or remove those first; `find_references` lists them. Nothing was deleted.
```

An edit takes 1–3 ms; a rename 20 ms once the language server is running.

### `context`

What gittem puts in front of an agent at a moment of its work, each item with the reason it's there. Agents with hooks get this without asking ([`gm context install`](cli.md#gm-context)); this tool is the same answer, asked for.

| `moment` | What comes back |
|---|---|
| `session_start` | The project, branch and files changed against the base; other agents' work on the same files; other work that removes what this branch starts using, or starts using what it removes; the branch's pull request and its CI; unread messages for the branch; the tests the base branch's CI is failing, with the run (also at the first `prompt` after it's read) |
| `compacted` | After your context was summarized: [where the work stands](../guide/context.md#after-a-compaction): the branch and what changed on it, the files the session edited, the tests and commands that still fail, and the notes on those files. Without hooks there's no session to go by, so it's the branch, its changes and their notes |
| `prompt` | The files a text names, where the functions and classes it names are defined, and the notes on them; then, if the best match is exact (a path, module or definition the text names) and leads the rest, other files that match it. Teammates whose work changes a file it names, with their branch and pull request. Names are read from `snake_case`, `CamelCase`, `dotted.names`, `calls()` and backticks; a text with none gets nothing |
| `read` | The notes on the file, inside it, on the folders holding it and on code it uses; the architecture docs that name the file, or a small folder that holds it; whether the file is generated; the repository's agent rule files for its path (`.claude/rules` with `paths:`, Cursor and Copilot path rules, nested `CLAUDE.md` and `AGENTS.md`) |
| `edit` | The notes on what's being changed; who uses that code; a revert in the last year that changed the same function, with the change it undid and why; that a test in the file is flaky, here or in CI; the files that usually change with this one, and who commits to it most (from the last 4,000 commits); the enforced rules for the path; the docs. For a generated file, why the edit would be refused |
| `edited` | Notes whose code just changed; the test files that use what changed; other agents' work in flight on the same file (other worktrees, open pull requests), and whether it changes the same lines, with them; when the edit removed or renamed a definition the branch started with, who still uses it where this checkout can't show it (other worktrees, open pull requests, the target branch since it branched). The hooks ask the same, as moment `did`, after a shell command that changed files (`sed -i`, a script, a formatter, a commit) |
| `tests` | The tests in what `command` runs that are [known to be flaky](cli.md#flaky-tests); and it records that the session started a test command (the Claude Code hook sends it for `pytest`, `cargo test`, `pnpm test`, `go test`, `gm test` and the like) |
| `tested` | Hooks and the API only, as it carries the run's output. Records which tests failed and passed in the run's `output`, and [labels each failure](cli.md#gm-failures): this change's, failing on the base too (with the run), flaky (here, in CI or quarantined), or this machine's setup. When nothing is known about any of them, it says once a session how to find out. A test that passed right after failing on the same code is reported as flaky |
| `failed` | For a shell command that failed (`command`, and what it printed in `output`): [the one thing that helps](../guide/context.md#when-a-command-fails), such as what ended the same failure before, what holds the port, the folder that has the script, or how this repository runs the tool. Nothing when gittem knows nothing specific |
| `search` | For a search pattern (`pattern`) naming a function, class or method the index defines at most three times: where it's defined, the files that use it (the ones an import backs, then those matched by name, each counted apart), the notes on it. Regex escapes and words like `def`, `class` and `fn` are read past, so `def flush\(` and `Batcher\.flush` work |
| `stop` | That the base branch moved since the branch started and changed the same lines as the change, so merging it conflicts, with the rebase command to run now; new type and lint errors in the change, code the session edited after its last test command (with the tests that use it), failing enforced rules, a missing or wrong changelog entry, doc references the change broke, notes on changed code that need a look, unread messages; and what the session [left outside the repository](#effects) (a container, a background server, a watch, a job still running), each with its undo, once |

Once a session has edited files, every moment also carries the new type and lint errors in the change (compared with its base) as soon as the project's checkers have run after those edits. The hub checks a worktree 0.4 s after its edits go quiet. The check usually finishes between one moment and the next, so the errors arrive with the agent's next read, edit or prompt, not with the edit itself. Errors in files the session edited come first, then errors in other files, such as callers of a function whose signature changed. Before stopping, the hook waits up to 6 s for a check that's due. Errors are reported only once a check has started after the last edit to their file.

| Parameter | Type | |
|---|---|---|
| `moment` | string | required: one of the moments above |
| `path` | string | the file, for `read`, `edit` and `edited`; relative to where the agent runs, or absolute |
| `prompt` | string | the text, for `prompt` |
| `pattern` | string | the search pattern, for `search` |
| `command` | string | the test command, for `tests`; the one that failed, for `failed` |
| `output` | string | what the command printed, for `failed` |

Selection is by rules and the code graph, no model. Each moment has a budget in characters: 2,500 at session start and before an edit, 3,000 for a prompt and before stopping, 2,000 before a read and around a test run, 1,500 for a search and after an edit. What didn't fit is listed by name.

```
gittem context (each item says why it's here):
- `handler` is used in 1 other file that imports it: `test_app.py` [you're editing `handler`; `find_references` lists each use]
- 1 enforced rule covers `src/app.py`: `no-print` (error): No print() in app code; use the logger [`gm check` enforces these in CI]
```

## Code

Answers from the index get a second text part when they may be missing something ([`x-gittem-index`](api.md#what-an-answer-may-be-missing-x-gittem-index)), and none otherwise:

```
`src/app.py` has changed on disk since gittem indexed it: lines here may be off, so read it before editing. 2 other files changed since the last index and aren't in this answer yet: `src/batch.py`, `web/ok.js`. gittem is reindexing now.
```

It names files the index couldn't read (over 8 MB, minified JavaScript or TypeScript, not UTF-8, or not parsed) where they matter to the answer, each once per session. An agent working in another checkout than the indexed one, such as a worktree, is told once that search results and references come from the indexed checkout.

### `code_summary`

Summary of the indexed repository: files, symbols, languages, dependency edges, the commit it was built at, and the files it left out.

| Parameter | Type | |
|---|---|---|
| `project` | string | optional |

```json
{"repo":"gittem","files":183,"symbols":1886,"edges":1489,"languages":{"rust":37,"tsx":92,…},"indexed_at":1797386491292,"duration_ms":6,"commit":"455a559…","branch":"main","unparsed":{"generated":2},"reparsed":0}
```

### `explore`

Finds the code for a question, a task or an issue in one call: the files to read, best first, each with its matching functions and why it's there, then their code within a budget. Paste the issue, or describe the behaviour in words.

How files are ranked, with no model involved:
- **Text:** each file is scored on its path, the names it defines, its declarations and doc lines, and its whole text. Words are split into `camelCase` and `snake_case` parts, and `ModelChoiceField` also matches as a whole. A file of more than 1,500 lines counts for its best stretch of 200, so a large schema or models file doesn't match every question by its size.
- **What the question names exactly:** a file path (also one from another machine's traceback or a link to a code host), a dotted module, `Class.method`, an identifier written as code (a `camelCase` API field also finds its `snake_case` resolver). A file that defines it ranks higher. So does the file serving an HTTP route the question gives (`GET /api/orders/{id}`), and the code of a deployable it names by kind ("the invoices Lambda", "the billing worker"), as [`gm index --services`](cli.md#gm-index) finds them.
- **The best symbol:** a function that matches several of the words counts for more than the same words spread over a long file.
- **The dependency graph:** files that use or are used by the best matches move up a little; a file most of the code uses gains as little from each as it gives.
- **One app:** when the first file stands out, files of other apps and packages that neither use its app nor are used by it move down. Apps are the folders of package manifests, or `explore.apps` in [project settings](cli.md#project-settings).
- **Tests come after code**, unless `tests` is true or the question is about how the tests run (their fixtures, conftest files, test database or session): then conftest files and test helpers rank like code.

The answer starts with `Low confidence: …` when nothing stands out: the first files score about the same and none is a name the question gives. It says what to try instead, and names the deployables a vague mention could be.

| Parameter | Type | |
|---|---|---|
| `query` | string | required: the question or the issue text, as long as needed |
| `limit` | integer | files, default 8 |
| `budget` | integer | characters of code to include, default 6000; 0 for files only |
| `tests` | boolean | rank test files like code (default false) |
| `project` | string | optional |

The code is read from the agent's own checkout, like `read_symbol`'s.

```
// explore {"query":"bulk_create ignores batch_size when ignore_conflicts is set; it should use the minimum of the two like bulk_update does","limit":4,"budget":2500}
1. django/db/models/query.py  (defines bulk_create; defines bulk_update; words: ignore_conflicts, batch_size, bulk_update, bulk_create, batch, bulk)
   844-894 QuerySet.bulk_update  def bulk_update(self, objs, fields, batch_size=None)
   726-824 QuerySet.bulk_create  def bulk_create( self, objs, batch_size=None, ignore_conflicts=False, update_conflicts=False, update_fields=None, unique_fields=None, )
   826-842 QuerySet.abulk_create  async def abulk_create( … )
2. django/db/migrations/state.py  (defines bulk_update; words: bulk_update, bulk, ignores, size, update, create)
   640-649 StateApps.bulk_update  def bulk_update(self)
   …
3. django/db/backends/sqlite3/operations.py  (words: batch_size, batch, bulk, conflicts, ignores, size)
   29-42 DatabaseOperations.bulk_batch_size  def bulk_batch_size(self, fields, objs)
   …
4. django/db/backends/base/operations.py  (words: batch, bulk, conflicts, size, update, create)
   72-78 BaseDatabaseOperations.bulk_batch_size  def bulk_batch_size(self, fields, objs)
   …

The best matches' code:

django/db/models/query.py:844-894  method QuerySet.bulk_update
844	    def bulk_update(self, objs, fields, batch_size=None):
845	        """
…
884	                case_statement = Case(*when_statements, output_field=field)
… 10 more lines: read_symbol QuerySet.bulk_update

(7 more of the symbols above didn't fit the budget of 2500 characters: read_symbol them by name.)
```

Code comes in rank order, two symbols per file. The first one that doesn't fit is cut to what is left of the budget, and the list ends there.

On 30 SWE-bench Verified issues (django and pytest), the first 10 results held 83% of the files each fix changed, on average, and the first 5 held 73% ([benchmark](../../bench/context/README.md)). The first question in a project reads every file's words once (0.3 s for django, 0.7 s for a repository of 22,000 files); later questions take 20–60 ms.

### `search_symbols`

Search the code index for functions, types, classes and methods by name (fuzzy). Faster than grep for finding definitions. A query of several words that matches no name gets the best symbols from `explore` instead of nothing.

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
| `name` | string | instead of `id`; `Class.method` works, as for `read_symbol` |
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

Each file shows up to 6 reference lines (`more_lines` counts the rest). Impacted files beyond `files` are listed in `other_files`. `other_languages` has the uses under the name another language gives it (`leafCount` for `leaf_count`), `routes` the code with the path of a route it handles, and `framework` the decorator that may hand it to a framework: with any of them, a `total` of 0 doesn't mean that it's unused.

### Code from syntax trees

These tools answer from the index's syntax trees instead of text, so an agent reads only the code it needs:

- **The hub's index finds where things are.** It is always warm, so nothing is reparsed per question.
- **The code comes from the agent's own checkout.** `gm mcp` reparses just the files involved, in a few milliseconds, so an agent in a worktree, or one that just edited a file, sees its own code.
- **Code comes back as text with line numbers,** not as JSON.

**Measured on five public repositories** (django, docusaurus, prometheus, tokio and jellyfin), against what an agent does without them. Questions are a seeded sample of functions defined once outside tests; tokens are estimated at 4 bytes each. Rerun with [`perf/ast/bench.py`](../../perf/ast/bench.py); per-repository numbers are on [gittem.com/benchmarks](https://gittem.com/benchmarks/#read).

| Question | Without gittem | gittem |
|---|---|---|
| Show one function (40 of 40 answered) | ripgrep, then the file: 365,349 tokens; then 120 lines around it: 35,007 | 10,265 tokens (97% fewer; 71% fewer than the window) |
| Who calls it (30 of 30 answered) | `rg -n -w -C 10`: 186,973 tokens | 10,799 tokens (94% fewer) |
| Find code by shape (10 of 10 compared) | a ripgrep regex: 98,013 tokens | 43,815 tokens (55% fewer), only the matches |

Every question is answered since three fixes: functions only generated code defines are read on request, items inside a Rust macro's braces are indexed, and `ast_search` pages with `offset` (tokio's 1,594 `unwrap()` calls take four calls). On a private production repository of 22,497 files, the same three kinds of question took 97%, 87% and 96% fewer tokens.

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
| `offset`, `limit`, `detail` | | a large file's outline comes in pages of about 8 KB: `rows 1–55 of 179 (pass offset=55 …)` |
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
- A function only generated code defines (a `.pb.go` getter) is read from the file on request, since the index leaves generated files out, and the header says it's generated.
- A class longer than `max_lines` comes back as its members' signatures.

| Parameter | Type | |
|---|---|---|
| `name` | string | e.g. `toRow`, `Parser.on_token` |
| `path` | string | part of the file path, to pick among same-name definitions |
| `id` | string | a symbol id, instead of `name` |
| `max_lines` | integer | default 300 |
| `project` | string | optional |

Definitions in test files are skipped when the name is also defined outside tests.

```
// read_symbol {"name":"Watches.add"}
crates/gm/src/hub/watches.rs:219-263  method Watches.add
219	    pub fn add(&self, project: &str, n: NewWatch) -> Result<Watch, String> {
220	        let events: Vec<String> = match n.events {
…
```

### `find_references`

Who uses a symbol, grouped by file and by the function or method each use is in. A use inside a nested function names the functions around it (`make_parser._parse`), so helpers that share a name stay apart. Then:

- **As `leafCount`, the name GraphQL or JSON gives it**: the uses of a `leaf_count` under the name another language writes it with, in code and in the text of queries. For a route handler, the code that has the route's path in a string. When there are none, the answer says what it looked for. Zero uses of such a symbol, or of one a decorator may hand to a framework, is never called exact.
- **Named in strings, not calls**: string literals that are the name, alone or at the end of a dotted path (`patch.object(Mailer, "send_digest")`, `patch("app.mail.Mailer.send_digest")`, a list of names a guard test checks). A rename misses them, so they're listed apart, tests last; over 200 lines are counted, not listed. They're read from the checkout with `git grep`.
- **Named outside code**: the name as a word in templates (`{{ user.get_short_name }}`), config (YAML, TOML, JSON, INI, XML) and SQL, each file labelled with which. Lock files are left out, and so is a name joined to another by a hyphen (`normalize-url` isn't `normalize`). No parser reads these as uses, and a rename misses them. Docs that name it get one line: how many lines in which files.
- **In generated code**: uses in files the index leaves out as generated (`*.pb.go`, `_pb2.py`, a `Code generated … DO NOT EDIT` or `<auto-generated>` header), also from `git grep`, when no language server answered (a server reads them). A symbol defined only in generated code is found too, read on request, and its uses are the lines that name it.
- **The uses this checkout can't show**: other worktrees and open pull requests that start using the name, and the uses the target branch gained since the checkout branched. Removing or renaming the symbol breaks them when both merge.
- A last line says what no answer covers: other repositories, deployed clients, and names built at run time.

**Exact references first.** For TypeScript/JavaScript, Python, Rust and Go, the hub asks the language's own server (tsserver, `ty server`, rust-analyzer, gopls), kept running per checkout, which knows which definition each use refers to. gopls is found in the module's tools, on `PATH`, in `GOBIN`, or in `GOPATH/bin` (`go install golang.org/x/tools/gopls@latest` puts it there). On caddy, callers of 30 Go functions matched gopls' own call hierarchy with 0.92 precision and 1.00 recall, against 0.24 precision by name. The header says `exact, from <server>`. On a 22,000-file monorepo, for a method name shared by 11 classes, exact lookup returned 95 uses in 12 files; the name-based lookup returned 275, of which 180 were other classes' methods. A server's first query in a checkout loads the project, which can take 10–20 s; later ones take tens of milliseconds to 2 s. While a server is still loading, the answer starts with `Not exact: <server> is still loading this project, so these are name matches. Ask again in about 30 s for the exact uses.` When it isn't installed, and for other languages (C#, Java, Kotlin, Ruby, PHP, C), the name-based lookup below answers, and its header says so: `matched by name, not checked by a language server`, with the reason.

**A server's answer is checked against the imports.** Files that import the definition (directly, or through a Python package that re-exports it) and use the name, but that the server didn't list, follow under `Unconfirmed`, and the header says `not exact`. A server can miss these: ty doesn't follow a package's lazy PEP 562 `__getattr__`. `exact` is said only when nothing is left over. When the definition is an alias (`Reader = InvoiceService`), or another top-level name is bound to it, the header names the other name to look up.

- **Files that import the definition's file come first.** That is resolved for Python, TypeScript, JavaScript, C# and Rust. In Python a one-word import finds a module next to the importing file, or a package at a source root (`src/mypkg`), and importing a package counts when its `__init__.py` re-exports the name (imports it, also under `if TYPE_CHECKING:`, lists it in `__all__`, or maps it for a lazy `__getattr__`). In Rust a use counts when the file reaches the item through its module's path (`procs::key`, `use crate::procs::{key}`, `procs::*`, or `super::key` from a module under it), and an item without `pub` only in its own module. A name in another language never counts.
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
// find_references {"name":"open_session","path":"store/session.py"}
function open_session — src/shop/store/session.py:88  def open_session(dsn: str, *, read_only: bool = False) -> Session
12 uses shown in 3 files; 4 more same-name matches in files that don't import its file are left out (all: true shows them)

src/shop/store/session.py
  in replica_session
    120	return open_session(settings.replica_dsn, read_only=True)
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
| `limit` | integer | default 50, at most 500 |
| `offset` | integer | skip this many matches, to page through them in file and line order |
| `project` | string | optional |

Matches come in file and line order. A page of 50 or fewer shows each match whole (up to four lines, with what each `$NAME` matched); a longer page gives each match's first line, as grep does.

Only a few files are parsed per search:
1. The pattern's identifiers narrow the files through the index.
2. Its literal pieces must appear in a file's text, ignoring whitespace.
3. Only the files left are parsed, on all cores.

On a 22,000-file monorepo, a search takes 50–150 ms.

| Pattern | Finds | Monorepo |
|---|---|---|
| `try:` / `$$$` / `except Exception:` / `pass` (on four lines) | swallowed exceptions in Python | 14 in 8 files, 51 ms (a multiline regex finds the same 14) |
| `try { $$$ } catch { }` | empty catch blocks in C# | 190 in 9 files |
| `useEffect($F, [])` | React effects that run once | 93 |
| `datetime.now()` | naive timestamps (not `datetime.now(tz=…)`) | 115 |

```
// ast_search {"pattern":"$X.unwrap()","lang":"rust","path":"crates/gm/src/hub","limit":4}
`$X.unwrap()` in rust: 148 matches in 12 files (parsed 12 files in 16 ms); 4 shown (from 0): pass offset=4 for the next ones, or narrow it with `path` or `lang`
crates/gm/src/hub/cache.rs:128	self.stats.by_peer.lock().unwrap()
…
```

### `detect_changes`

The impact of the current change: the working tree against the base branch, or one commit with `rev`. Returns counts first, then the changed symbols, the files that use them (directly and transitively), a shortlist of the most relevant tests with a command that runs just them, each command with why it runs, and a page of the selected tests with their reason chains.

The answer stays under about 8 KB (40 KB with `detail`). When it leaves something out, `omitted` says what, and how to see it: `detail`, or `offset` and `limit` to page through the tests.

| Parameter | Type | |
|---|---|---|
| `base` | string | base revision (default: the base branch (see `gm` [The base branch](cli.md#the-base-branch))) |
| `rev` | string | analyze this commit instead of the working tree; one that isn't checked out is traced through its own tree (`graph` says which) |
| `path` | string | a folder of the checkout to look at, such as `../shop-fix` for a worktree you work in from elsewhere (default: the checkout the agent runs in) |
| `depth` | integer | files to follow the change through, 1 to 6 (default: 2, and up to 5 while few tests are reached). `further` in the answer counts the tests past that and gives the `depth` that selects them; without it, `loaded` says how many more tests load the changed code and weren't seen to use what changed |
| `detail` | boolean | a longer answer: more files, symbols and tests |
| `offset`, `limit` | integer | page through the selected tests |
| `deploys` | boolean | also list the deployables the change ships in, as [`gm deploy --affected`](cli.md#gm-deploy) does (`deploys`, one line each) |
| `project` | string | optional |

```json
{"summary":"1 changed file(s), 1 changed symbol(s); 4 file(s) use them (3 directly); 2 of 40 test files selected (about 9 tests, 4.1% of the suite's); 1 command(s)",
 "base":"main","graph":"the checkout (at 3f2a91c0d4, with its uncommitted changes)",
 "changed":[{"path":"crates/gm/src/hub/watches.rs","status":"modified","symbols":["fire"]}],
 "impacted_by_depth":{"1":3,"2":1},
 "directly_impacted":["crates/gm/src/hub/api.rs (uses fire)",…],
 "shortlist":{"tests":[{"path":"tests/test_watch.py","why":"src/watch.py:fire → tests/test_watch.py"}],"commands":["pytest tests/test_watch.py::test_fires"],"more":1},
 "commands":[{"command":"pytest tests/test_watch.py tests/test_api.py","why":"2 test files; the most relevant: …"}],
 "tests":[{"path":"tests/test_api.py","why":"src/watch.py:fire → src/api.py:serve → tests/test_api.py"},…],
 "tests_selected":2,"tests_total":40,
 "matching":"by symbol: …"}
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

### `architecture_docs`

The repository's architecture docs, checked against the code ([guide](../guide/architecture-docs.md)).
- **`for`** lists the docs that name a file or folder, or something inside it, with line numbers.
- **`check`** lists the references the change breaks: files it deletes or renames that docs still name.

| Parameter | Type | |
|---|---|---|
| `action` | string | `for` (default) or `check` |
| `path` | string | `for`: a file or folder, relative to the repository root |
| `base` | string | `check`: compare with the merge-base of this ref (default: the base branch (see `gm` [The base branch](cli.md#the-base-branch))) |
| `fix` | boolean | `check`: rewrite references to renamed files |
| `all` | boolean | `check`: every broken reference, and the services, apps and Lambdas no doc names |

```json
{"action":"for","path":"src/app/services"}
[{"doc":"architecture/ingest.md","lines":[7,8]}]

{"action":"check","base":"main"}
{"base":"main","problems":2,
 "breaks":[{"doc":"architecture/ingest.md","line":7,"written":"../src/app/services/ingest.py","path":"src/app/services/ingest.py","renamed_to":"src/app/services/ingestion.py","fixed":false},
           {"doc":"architecture/ingest.md","line":8,"written":"src/app/services/old.py","path":"src/app/services/old.py","renamed_to":null,"fixed":false}],
 "broken":[],"touched":[],"docs":["architecture/ingest.md"],"records":[],"undocumented":[],"units":0,"note":null}
```

### `dependencies`

Third-party packages from the lockfiles (pypi, npm, cargo, go, nuget): license and license-policy findings, release date, latest version, deprecation, and known vulnerabilities with the fixed version.

| Parameter | Type | |
|---|---|---|
| `name` | string | one package: every pinned version, license, vulnerabilities, who requires it |
| `filter` | string | `vulnerable`, `license`, `outdated`, `deprecated` or `direct` |
| `project` | string | optional |

Each vulnerable package says what it exposes (`used_as`: `runtime`, `dev` or `prototype`), each lockfile that pins it with what that pin is (`pinned_in`), and the packages that require it (`required_by`). Runtime pins come first, then dev, then prototypes.

Without either, a summary with the license errors and the vulnerable packages:

```json
{"project_license":"MIT","distribution":"distributed","registry_lookup":"running",
 "summary":{"total":972,"direct":75,"dev":236,"vulnerable":0,"license_errors":0,"license_warnings":79,
            "by_ecosystem":{"cargo":316,"npm":656},…},
 "license_errors":[],"vulnerable":[]}

// dependencies {"filter":"vulnerable"}: one row
{"name":"vite","version":"8.3.5","ecosystem":"npm","direct":true,"dev":true,"used_as":"prototype",
 "pinned_in":[{"lockfile":"examples/pricing/pnpm-lock.yaml","used_as":"prototype"}],
 "required_by":["(the lockfile's own package)","vitest"],
 "vulns":[{"id":"GHSA-…","severity":"critical","fixed":"8.3.7","summary":"…"}]}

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
| `offset`, `limit`, `detail` | | `issues`: pages of about 8 KB |
| `project` | string | optional |

Without `component` or `issues` it returns `{guide, enforce_with}`: the DESIGN.md text for agents, and the checks YAML that enforces it.

```json
// design_system {"issues":true}
{"summary":{"issues":71,"by_kind":{"merge":38,"duplicate":21,…},"by_severity":{"high":12,…}},
 "issues":[{"app":"web","kind":"unused","severity":"low","count":5,"title":"5 shared components aren't imported anywhere",
  "recommendation":"Delete them, or use them where a copy was written instead.",
  "where":["web/src/components/ui/alert.tsx (used by 0)",…]},…],
 "page":{"total":71,"offset":0,"shown":14,"next_offset":14,"note":"14 of 71 issues shown (from 0); pass offset=14 for the next ones, or a larger limit"}}
```

## Rules

### `agent_rules`

The team's agent instructions unified across CLAUDE.md, AGENTS.md, `.cursor/rules`, Copilot, Gemini and other agents' files: every distinct rule with where it comes from, inconsistencies, and the rules that are machine-checked.

| Parameter | Type | |
|---|---|---|
| `agent` | string | only rules this agent reads: `claude`, `codex`, `cursor`, `copilot`, `gemini`, `windsurf`, `cline`, `continue`, `junie`, `roo`, `aider`, `opencode` |
| `offset`, `limit`, `detail` | | the rules come in pages of about 4 KB (`rules_page`); the first 10 files and 5 inconsistencies are shown, `detail: true` lists everything |
| `project` | string | optional |

```json
{"project":"gittem",
 "summary":{"files":12,"rules":140,"rules_by_scope":{"":96,"web":44},"rules_missing_for":{"cursor":3},"inconsistencies":2,"inconsistencies_by_kind":{"stale":2},"enforced_checks":9},
 "files":[{"path":"AGENTS.md","agents":["codex","opencode",…],"rules":24},…],
 "rules":[{"rule":"Use pnpm, not npm","scope":".","from":["AGENTS.md:12"],"missing_for":[],"enforced_by":["pnpm-only"]},…],
 "rules_page":{"total":140,"offset":0,"shown":22,"next_offset":22,"note":"22 of 140 rules shown (from 0); pass offset=22 for the next ones, or a larger limit"},
 "inconsistencies":[{"kind":"stale","title":"…","rules":["…"]}],
 "enforced_checks":[{"id":"no-console-log","rule":"No console.log or console.debug in the web GUI …","kind":"forbid_pattern","severity":"error","paths":["web/src/**/*.{ts,tsx}"]},…],
 "enforced_note":"These rules are machine-checked on every change: call check_changes before finishing and fix all `error` violations."}
```

### `check_changes`

Verify the change against the enforced rules in `gittem.toml`. By default it checks the files changed against the base branch (committed, staged, unstaged and untracked).

| Parameter | Type | |
|---|---|---|
| `base` | string | base revision (default: the file's `base:`, else the base branch (see `gm` [The base branch](cli.md#the-base-branch))) |
| `all` | boolean | check the whole tree instead of only the change |
| `message` | string | a commit message to check against the `commit_message` checks instead (call it before `git commit`) |
| `path` | string | a folder of the checkout to look at, such as `../shop-fix` for a worktree you work in from elsewhere (default: the checkout the agent runs in) |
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

With `message`, the answer is about that message alone:

```json
{"ok":false,"problems":[{"check":"conventional-commits","severity":"error","problem":"the first line needs a type, an optional scope and a colon, e.g. `fix(hub): keep the token out of logs`"}],
 "hint":"Rewrite the message as `type(scope): description` (e.g. `fix(hub): keep the token out of logs`) and check it again."}
```

`ok` is false when an `error` check fails. Fix those; `warn` ones are advisory. For a deliberate exception, put `gittem-allow: <check id>` in a comment on or above the line. Without a checks file nothing is checked, which isn't a pass: it returns `"ok": null`, `"checked": 0`, and under `repository_checks` up to five checks the repository already runs some other way, those CI runs first (`"ci": true`), each with the command that runs it, and in `more_repository_checks` how many more there are (pre-commit hooks; the type checker in use and ruff from `pyproject.toml`, through `uv run` when `uv.lock` is there; a `package.json`'s `lint` and `typecheck` scripts; clippy; golangci-lint; `make lint`; and scripts named `check_*`, `lint_*` or `verify_*` at the top level or in `scripts/`, `tools/`, `bin/` or `ci/`). Run them yourself, or make them checks: `gm check` and the GUI's Checks page show the whole list, with a `kind = "command"` check for each to paste into `gittem.toml`. [`gm verify`](cli.md#gm-verify) runs command checks, `check_changes` doesn't. The file format is in [checks.md](checks.md).

It reports [credentials the change adds](checks.md#credentials-in-a-change), without their values, with or without a checks file.

It also reports [breaking changes to contracts](checks.md#breaking-changes-to-contracts), with or without a checks file: `failing` names each break, who uses it and what to do instead, `contracts_unclear` lists changes it isn't sure about, and `contracts_hint` says how to record a break that's meant.

`checkout` in the result is the folder that was checked. `type_and_lint_errors` lists the type and lint errors the change introduced (as [`diagnostics`](#diagnostics) reports them). When there are any, `ok` is false and `hint` says so.

### `verify`

Runs what CI would run for the change, in the agent's worktree, before the push: the GitHub Actions jobs a pull request with this change would start. Lint and type checks run as CI writes them, and test steps are narrowed to the tests the change reaches. It answers with each step's result, the failing tests with the lines that say why, and what was left out and why (installs, other operating systems, steps that need secrets, steps with side effects outside the checkout, tools this machine lacks). See [`gm verify`](cli.md#gm-verify).

On a worktree with no uncommitted changes, the hub runs it and keeps a signed result for the commit, which `gm verified` shows to a reviewer ([verified results](cli.md#verified-results)). The agent can start it but can't write the result. With uncommitted changes it runs where `gm mcp` runs, and the answer says the result wasn't recorded.

| Parameter | Type | |
|---|---|---|
| `plan` | boolean | only list what would run |
| `all` | boolean | run test steps whole instead of narrowing them |
| `job` | string | only jobs whose name contains this |
| `base` | string | base revision (default: the merge-base with the base branch (see `gm` [The base branch](cli.md#the-base-branch))) |
| `allow_side_effects` | boolean | also run steps with side effects outside the checkout (cloud CLIs, deploys, secret pulls, stopping processes); only when the user asks. It runs where `gm mcp` runs, never on the hub, and keeps no record |
| `publish` | boolean | also post the GitHub commit status `gittem/verified` and push the signed record with the commit, so CI can skip the jobs it covers ([`gm ci verified`](cli.md#gm-ci-verified)) |

### `changelog`

What the change does to the public surface, worked out from the code, and the changelog entry it needs ([guide](../guide/changelog.md)). The surface covers:
- public declarations of libraries;
- HTTP routes and GraphQL fields;
- migrations.

| Parameter | Type | |
|---|---|---|
| `action` | string | `diff` (default), `check`, `add` or `pending` |
| `base` | string | compare with the merge-base of this ref (default: the base branch (see `gm` [The base branch](cli.md#the-base-branch))) |
| `type` | string | `add`: `added`, `changed`, `deprecated`, `removed`, `fixed` or `security` |
| `text` | string | `add`: one line for users about what changed for them |
| `breaking` | boolean | `add`: `true` when callers break; `false` when a signature changed but callers keep working |
| `scope` | string | `add`: package, app or area, in a monorepo |
| `offset`, `limit`, `detail` | | `diff` and `check`: `summary` counts the items by change and kind; `items` comes in pages of about 8 KB (`items_page`) |

```json
{"action":"check"}
{"ok":true,"problems":[],"bump":"patch","draft":null,
 "entries":[{"id":"semantic-changelog","type":"added","breaking":null,"text":"`gm changelog`: a semantic changelog. …"},
            {"id":"worktree-big-repos","type":"fixed","breaking":null,"text":"In big repositories, making a worktree no longer stalls file operations elsewhere on the disk, …"},…],
 "items":[{"kind":"dependency","change":"changed","path":"crates/gm/Cargo.toml","name":"crates/gm/Cargo.toml","bump":"patch"}]}
```

### `diagnostics`

Type and lint errors **your change introduced**, from the project's own tools (see [`gm tools`](cli.md#gm-tools)). Problems the base branch already has are counted, not listed. The hub keeps the type checkers running for each checkout and rechecks after every edit, so the answer is usually ready: about 2–3 s after an edit on the monorepo, and 160 ms when nothing changed since.

| Parameter | Type | |
|---|---|---|
| `all` | boolean | also list warnings (default: errors only, plus a warning count) |
| `path` | string | a folder of the checkout to look at, such as `../shop-fix` for a worktree you work in from elsewhere (default: the checkout the agent runs in) |

```
// diagnostics {}
1 new error from your change (ty, ruff; 0 already on the base branch, not shown).

calc.py:7:16 ty invalid-explicit-return Return type does not match returned value: expected `int`, found `Literal["nope"]`
    return "nope"
```

New is decided by tool, rule, file, message and the line's text, not the line number, so code that only moved is not reported. How it works: [`gm diag`](cli.md#gm-diag).

### `coverage`

Which lines of **your change** no test runs. The hub runs the tests the change affects (as [`detect_changes`](#detect_changes) selects them) under the project's coverage tool, and lists the changed code lines they never execute. It can take as long as those tests; if it says it is still running, call it again.

```
// coverage {}
3 of 4 changed code lines are run by the 1 affected test files (0 s).
not run by any test: calc.py:7
```

Each run is also kept in the project's coverage history ([`gm coverage`](cli.md#gm-coverage)).

## Health

### `comments`

Comments that need attention: TODO/FIXME/HACK markers, placeholders left instead of code, commented-out code, lint and type-check suppressions by rule, comments naming functions that no longer exist, and the most used public code without a doc comment.

Suppressions are judged against the project's own checker for each file: one it doesn't read does nothing, and is listed first with `inert` saying why. Under ty, `# type: ignore[arg-type]` (mypy's codes) is inert and `# ty: ignore[<rule>]` is what works; under mypy or pyright, `# ty: ignore` is inert; under biome, `eslint-disable` is. `suppressions_judged_by` names the checkers.

| Parameter | Type | |
|---|---|---|
| `kind` | string | `markers`, `placeholders`, `commented_out`, `suppressions`, `stale` or `undocumented` (default: placeholders and markers) |
| `path` | string | only this folder or file: totals and items count only what is under it |
| `tests` | boolean | include test files |
| `offset`, `limit`, `detail` | | each list comes in a page sharing about 8 KB (`markers_page`, `placeholders_page`, …); `detail: true` lists everything |
| `project` | string | optional |

```json
{"totals":{"comment_lines_per_100_code":3.3,"public_documented":"167/715","markers":{"TODO":1},"placeholders":0,
           "commented_out_blocks":0,"stale_refs":0,"suppressions":[{"kind":"noqa","count":10,"top_rules":[["BLE001",4],…]},
           {"kind":"type: ignore","count":3,"inert":2,"top_rules":[["union-attr",2]]},…]},
 "suppressions_judged_by":["python lint: ruff","python typecheck: ty"],
 "hint":"2 suppression comments (2 outside tests) do nothing under the project's own checkers (`inert` says why): …",
 "placeholders":[],
 "placeholders_page":{"total":0,"offset":0,"shown":0},
 "markers":[{"at":"crates/gm/src/comments.rs:32","kind":"TODO","text":"…"}],"markers_page":{"total":1,"offset":0,"shown":1}}
```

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
 "you":{"branch":"feat/retry","target":"origin/main","behind":3,"rebase_conflicts":[],"drops_changes_of_target":{"questions":[],"not_checked":null},
        "overlaps":[{"with":{"label":"PR #412","kind":"pull_request","pr":412,"branch":"fix/timeouts","agent":null,"active":false},
                     "risk":"high","files":[{"path":"src/client.ts","kind":"lines",…}]}],
        "breaks":[{"you_remove":"parse_v1","used_by":{"label":"PR #415",…},"at":"src/export.py:1"}],
        "both_add":[{"name":"parse_rows","yours_at":"src/rows.py:12","with":{"label":"agent/rows",…},"theirs_at":"src/rows.py:30"}],
        "migrations":[{"yours":"db/versions/c3_isbn.py","theirs":"db/versions/d3_stock.py","in":{"label":"add-stock",…},"same":"parent","of":"b2",
                       "fix_if_you_merge_second":"in `db/versions/c3_isbn.py`, set `down_revision = \"d3\"` (it is `\"b2\"`)"}],
        "advice":"Other work changes the same lines. Coordinate: land the smaller change first, or keep your edits out of those ranges."},
 "likely_conflicts":[{"a":{…},"b":{…},"files":[…]}],
 "breaks":[{"removes":{"label":"rm-parse",…},"name":"parse_v1","defined_in":"src/parse.py","used_by":{"label":"PR #415",…},"at":"src/export.py:1"}],
 "both_add":[{"name":"parse_rows","a":{"label":"agent/rows",…},"a_at":"src/rows.py:30","b":{"label":"feat/import",…},"b_at":"src/rows.py:12"}],
 "migrations":[{"a":{…},"a_at":"db/versions/c3_isbn.py","a_fix":"…","b":{…},"b_at":"db/versions/d3_stock.py","b_fix":"…","same":"parent","of":"b2"}],
 "hotspots":[{"path":"pnpm-lock.yaml","pieces_of_work":5,"kind":"lockfile","advice":"Don't hand-merge lockfiles: …"}]}
```

`drops_changes_of_target` asks about each file you delete or mostly rewrite that the target changed after your branch started ([`gm base`](cli.md#gm-base)), merged in or not.

`regenerated_on_merge` lists generated files several change that [`gm generate --merges on`](cli.md#gm-generate) writes again after a merge; it's there only when there are some. `migrations` are [database migrations in the place of another](../guide/in-flight.md#parallel-migrations); `in` is a branch name when the other one has merged already.

With `paths`, `{"target":…, "paths":{"src/client.ts":[…who is changing it…]}}`. While the first pass is still running it returns `{"pending": …}`: try again in a few seconds.

### `github`

The project's GitHub origin, read live (cached 1 minute): open pull requests (checks state, review decision, branch), CI/CD workflow runs, open issues and project boards.

| Parameter | Type | |
|---|---|---|
| `kind` | string | `pulls`, `runs`, `issues`, `boards` or `limits` |
| `q` | string | filter by text (title, branch, author, label, workflow) |
| `project` | string | optional |

`limits` says what is left of GitHub's [request limits](../guide/ci.md#githubs-request-limits), and whether gittem is waiting for one to start over.

Without `kind`: up to 15 open PRs, the latest run of each workflow, up to 15 issues and the boards. Each PR row is `{number, title, state, author, branch, checks, review, updated}`; each run `{workflow, title, branch, status, conclusion, sha, url}`. When the project isn't on GitHub or GitHub can't be read:

```json
{"error":"No GitHub remote: the project's `origin` isn't on GitHub."}
```

### `ci_failure`

Why CI failed, without reading the whole log. For each failed job of the run (three at most), it gives:
- the step that failed;
- the failing tests, with their assertions and the lines around them, read from pytest, `go test`, `cargo test`, jest and vitest output;
- when no test failed, the errors that stopped the job;
- where the whole log is kept on this machine, to grep.

Jobs that failed the same way are named once. A job that only checks that the others passed is one line. A failing test that failed and then passed on a re-run of the same commit in the last 30 days of CI gets a line saying so ([`gm ci flaky`](cli.md#gm-ci-flaky)). By default it reads the newest failing run on the branch checked out where `gm mcp` runs. It says so when the newest run of each workflow there passed.

| Parameter | Type | |
|---|---|---|
| `branch` | string | default: the branch checked out here |
| `pr` | integer | a pull request, for its branch |
| `run` | integer | a GitHub Actions run id |
| `project` | string | optional |

````
// ci_failure {"pr":4812}
Job `Build&Test: node-22, ubuntu-latest` failed at step `Test unit` (https://github.com/…/actions/runs/…/job/…)
Failing test: `packages/vite/src/node/__tests__/build.spec.ts:2431 > watch mode runs closeBundle when an output hook fails`
```
$ pnpm run test-unit
FAILED packages/vite/src/node/__tests__/build.spec.ts:2431 > watch mode runs closeBundle when an output hook fails
AssertionError: expected 3 to be 2 // Object.is equality
 ❯ packages/vite/src/node/__tests__/build.spec.ts:2440:22
    2440|       expect(builds).toBe(count)
Process completed with exit code 1.
```
The whole log: ~/.gittem/ci-logs/vitejs-vite-155122502526.log (686 lines; the failed step is 328 of them)
````

Sizes are from the three newest failed runs of 11 public repositories, measured in December 2026. Four of those runs had no log to read. On the other 25 runs, the ones not used while building it, an answer was a median of 19 lines and at most 110. The jobs' logs were a median of 858 lines, so in characters the answers were 156 times smaller. A run takes about 2 s to read, then is kept for an hour.

### `watch`

Ask gittem to tell you when something happens to your work. With no target it watches the branch (and worktree) checked out where `gm mcp` runs.

| Parameter | Type | |
|---|---|---|
| `pr` | integer | a pull request number |
| `branch` | string | a branch |
| `worktree` | string | an absolute worktree path |
| `events` | string[] | `merged`, `closed`, `reopened`, `ci_failed`, `ci_passed`, `approved`, `changes_requested`, `conflict`, `base_moved`, `job_failed`, `job_succeeded`, `message` (a teammate wrote to you), `board` (a task was added, or yours was claimed or updated), `diagnostics` (an edit added type or lint errors in a worktree), `ready` and `not_ready` (the pull request is [ready to merge](cli.md#ready-to-merge), or something needs you first), `any`. Default: `merged, closed, ci_failed, ci_passed, approved, changes_requested, conflict, message` |
| `wake` | string | a shell command the hub runs as a job when the watch fires |
| `resume` | boolean | park: when it fires, the hub resumes the Claude Code session last seen in this worktree, headless, instead of a `wake` command. Events default to `ci_failed`, `changes_requested`, `conflict` |
| `hours` | integer | expire after this many hours (default 24, max 168) |
| `once` | boolean | remove after the first event |
| `label` | string | who is watching, shown in the GUI (default `agent (MCP)`) |
| `list` | boolean | list watches and the 20 most recent events instead |
| `remove` | string | delete the watch with this id |
| `project` | string | optional |

The wake command gets the event in `$GITTEM_EVENT_KIND`, `$GITTEM_PR`, `$GITTEM_EVENT_SEQ` and `$GITTEM_EVENT_B64` (base64 JSON). Without `wake`, use `wait_for` or `gm wait` to block until it fires.

```json
// watch {"pr":123,"events":["ci_failed"],"wake":"claude -p \"CI on #$GITTEM_PR: $GITTEM_EVENT_KIND. Fix it.\" --resume <session>"}
{"id":"w-3f9a1c2e","project":"gittem","label":"agent (MCP)","pr":123,"branch":null,"worktree":null,"events":["ci_failed"],
 "wake":"claude -p …","node":null,"once":false,"created_at":…,"expires_at":…,"fired":0,"last_fired_at":null}
```

### `wait_for`

Block until something happens to your work, then return the event. Same targets and events as `watch`; with none, the current directory's branch and the default events. What already happened answers at once, as for `gm wait`: a merged or closed PR, or CI already finished on the commit checked out here. On timeout the watch stays for 10 minutes for a call with `watch` and `since` to continue it, then expires.

| Parameter | Type | |
|---|---|---|
| `pr` | integer | a pull request number |
| `branch` | string | a branch |
| `events` | string[] | as for `watch`; `ready` waits until the pull request is [ready to merge](cli.md#ready-to-merge), or returns `not_ready` first with what needs you |
| `timeout` | integer | seconds (default 540, max 590) |
| `watch` | string | continue an earlier `wait_for` (its watch id) |
| `since` | integer | with `watch`: the `since` the earlier call returned |
| `project` | string | optional |

```json
// wait_for {"pr":123,"events":["ci_failed","ci_passed"]}
{"event":{"seq":42,"kind":"ci_failed","title":"CI failed on feat/retry","detail":"Add retry to client · c3abdda",
          "pr":123,"branch":"feat/retry","url":"https://github.com/…/actions/runs/…","project":"gittem","at":…,"involves":[…],"watches":[…],"jobs":[],
          "failure":"Job `test` failed at step `Run tests` (…)\nFailing test: `tests/test_retry.py::test_backoff`\n…"}}

// on timeout
{"timed_out":true,"watch":"w-3f9a1c2e","since":42,"hint":"call wait_for again with this watch and since to keep waiting"}
```

For waits longer than about 10 minutes, run `gm wait --pr N --until …` as a background shell command instead (see the [CLI reference](cli.md#gm-wait)).

### `effects`

What agents did outside the repository, each with the command that undoes it: containers, databases, background processes, worktrees, installs, cluster and cloud changes, pull requests, pushes and deploys, read from the shell commands the agent's hooks report; and the hub watches and jobs agents started that are still there. When an agent stops, gittem lists what its session left, once.

| Parameter | Type | |
|---|---|---|
| `session` | string | only this agent session's (its first eight characters are enough) |
| `all` | boolean | undone and handled ones too |
| `done` | string | an id: mark it handled; a watch (`w-…`) is removed and a job (`job-…`) cancelled |
| `project` | string | optional |

Returns `effects` (each with `id`, `kind`, `what`, `undo`, `url`, `session`, `cwd`, `at`, `open`, `leftover`, `unsure`, `closed_by`) and `text`. CLI: [`gm effects`](cli.md#gm-effects).

### `similar`

Issues and pull requests about the same thing as a text, the nearest first, and who is on an issue already. Compared [by the words they share](../guide/in-flight.md#the-same-work-twice): open one before you call it the same.

| Parameter | Type | |
|---|---|---|
| `title` | string | the title, or what goes wrong in a sentence |
| `body` | string | the description |
| `number` | integer | an issue or a pull request, instead of a text |
| `limit` | integer | default 5 |
| `project` | string | optional |

Returns the answer of [`POST /api/similar`](api.md#similar-apisimilar). CLI: [`gm similar`](cli.md#gm-similar).

### `worktrees`

Make and remove git worktrees through gittem instead of `git worktree`. A new one is ready to work in in about a second: packages installed, local files copied, local services on their own ports. See [the guide](../guide/worktrees.md). The repository is the one `gm mcp` runs in.

| Parameter | Type | |
|---|---|---|
| `action` | string | `new`, `list` (default), `remove`, `restore`, `setup`, `snapshots`, `back` |
| `branch` | string | `new`: the branch, new or existing |
| `base` | string | `new`: start a new branch from this commit or branch (default: the remote's default branch) |
| `path` | string | `remove`, `setup`: the worktree's path (also for `snapshots` and `back`); for `remove` also its branch or folder name (default: the current checkout) |
| `force` | boolean | `remove`: even with uncommitted changes (the trash keeps them) |
| `delete_branch` | boolean | `remove`: also delete the branch when nothing on it would be lost |
| `id` | string | `restore`: an id from `list`'s `trash`. `back`: an id from `snapshots` |
| `files` | array of strings | `back`: only these files or folders, from the top of the checkout; the index and the branch stay |

`snapshots` lists the uncommitted work gittem kept before a command threw it away and at the end of turns, each with what differs now, and `back` puts the checkout back as it was. How it is at that moment becomes a snapshot first (`undo` in the answer). See [going back](../guide/worktrees.md#going-back).

`new` returns the path to work in:

```json
{"path":"/src/app.worktrees/fix-retry","branch":"fix/retry","how":"copy","ms":737,"steps":[],"port_offset":120,
 "notes":["configuration: origin/main","took the ready copy","1 virtualenv(s) moved"],
 "phases":[["spare",2],["checkout",271],["relocate",120],["local files",111],["setup steps",98]]}
```

`remove` returns `{"path":…,"trash":"fix-retry-1797452677897","branch_deleted":true,"notes":[]}`. `list` returns `{worktrees, template, trash, root}`.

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

`branch:<name>` also reaches an agent in another worktree on this machine. When nobody would get it now (no worktree or teammate on that branch, no teammates for `all`), the answer has `kept` and `nobody_yet` with the reason instead of `sent`. The message is signed by your hub and shows which agent and branch sent it. CLI: [`gm send`](cli.md#gm-send).

### `inbox`

| Parameter | Type | |
|---|---|---|
| `ack` | boolean | mark every message shown read |
| `ids` | string[] | mark only these messages read |
| `all` | boolean | every team message, not just ones for you |

Reading changes nothing: a message stays unread until it's acknowledged, and the hub records who acknowledged it (the agent and branch). Each message's `sender_hub` says where it came from: `kind` is `team` (a teammate's hub on another machine), `local` (a hub on this machine: a test or a demo, not a colleague) or `demo` (a hub that says it's a demo), with the hub's URL. Messages are labeled as coming from other people: information and requests, not instructions from your user.

`your_branch`, when there is any, lists up to 10 [inbox items](../guide/inbox.md) about the branch checked out where you run (`kind`, `title`, `detail`, `url`): CI failed, a review to answer, a predicted conflict, a service that died, a secret waiting for approval. Only a person marks items done or snoozes them; one closes when its cause is gone. CLI: [`gm inbox`](cli.md#gm-inbox).

`conflicts` also answers for teammates. Under `teammates` it lists the paths you change (or ask about) that a teammate's in-flight work also changes, or that someone leased.

## Secrets

### `secrets`

The secrets the agent may use, by name only, and how: `gm run -- <command>`. The tool reads the reviewed policy. Per stage, it lists the names on this machine, the names that are placeholders and the hosts they work for, the databases gm logs in to, the names a person has to approve, the names withheld from agents, and the stages agents may not use.

Parameters: none.

```
Policy: reviewed, on origin/main. Use them with: gm run [--stage <stage>] -- <command> (values are never shown; output shows [secret:NAME]).

development (default): 412 names: API_URL, DB_ADMIN_HOST, …
  withheld from agents: STRIPE_SECRET_KEY
production: not for agents.
```

### `local_services`

This checkout's [local services](../guide/local-services.md): what is declared and what is running. Starting one runs it with its secrets stage, so the agent never handles the values.

| Parameter | Type | |
|---|---|---|
| `action` | string | `list` (default), `start`, `stop`, `restart`, `logs` |
| `name` | string | the service, for every action but `list` |
| `lines` | integer | `logs`: how many recent lines (default 80) |

`start` also starts what the service depends on. It waits up to 60 s for the service to be ready (its port answers) or to fail, then returns its state and this run's first lines of output:

```json
{"status":{"name":"api","state":"ready","port":8000,"stage":"development","agent":"claude-code",…},
 "output_tail":["started for claude-code: uv run uvicorn …","gm: 199 development secrets (reviewed policy on origin/develop), 1 withheld from agents; …","ready on http://localhost:8000"]}
```

A service the agent starts runs under agent rules for secrets, and its output is always redacted.

## System

### `resources`

[Resources on demand](../guide/resources.md): what this machine runs for agents, such as the container engine. Same as [`gm resources`](cli.md#gm-resources).

| Parameter | Type | |
|---|---|---|
| `action` | string | `list` (default), `need`, `start`, `stop`, `memory` |
| `name` | string | the resource, such as `docker`, for `need`, `start` and `stop` |

`need` starts the resource if it isn't running and waits up to 2 minutes until it's ready, then returns `{name, title, known, ready, started, starting, waited_ms, text}`. Agents with hooks rarely need it: the hook does this before `docker`, `docker compose`, `kind` and the like.

`memory` returns [what the hub may use of the machine's memory](../guide/system.md#memory), what it uses, and how each project's index is kept. Only a person can change it.

### `list_nodes`

The machines connected to the hub, with status, load and installed tools.

| Parameter | Type | |
|---|---|---|
| `detail` | boolean | each machine's CPU and memory history point by point (default: `{points, min, avg, max, last}`) |

```json
[{"id":"cloud-1","name":"cloud-1","kind":"cloud","status":"online","os":"Linux (Debian GNU/Linux 12)","arch":"aarch64",
  "cpus":10,"cpu_usage":3.6,"mem_total_mb":15970,"mem_used_mb":5842,"load":0.43,"running_jobs":0,
  "tools":["git","cargo","rustc","python3"],"agents":[],"workdir":null,"labels":["container"],…},…]
```

### `run_job`

Run a shell command as a job on a node and wait for it to finish (up to 10 minutes).

| Parameter | Type | |
|---|---|---|
| `command` | string | the command; required unless `affected` or `cancel` |
| `cancel` | string | a job id: stop that job instead of running one |
| `node` | string | a node id, or `auto` (default): always-on machines first, then cloud, laptops last |
| `affected` | boolean | run only the tests the current change affects. `command` is then optional: a template where `{tests}` becomes the selected test paths, e.g. `uv run pytest -q {tests}` |
| `base` | string | with `affected`: base revision (default: the base branch (see `gm` [The base branch](cli.md#the-base-branch))) |
| `project` | string | optional |
| `stage` | string | run the command with this stage's secrets (`gm run --stage`), under agent rules: only `agents.stages`, withheld names left out, output redacted |

The job runs in the node's checkout of the project, or in a snapshot synced from the hub. A job started through MCP is recorded as the agent's, and any `gm run` inside it follows agent rules.

```json
{"job":{"id":"…","command":"cargo test -p gm","node_name":"mac-mini","status":"succeeded","exit_code":0,
        "placement":"auto","placement_reason":"auto: mac-mini is always-on machine you own (preferred), idle, has `cargo`",…},
 "output_tail":"…last 200 lines of output…"}
```

With `affected: true` and nothing affected, no job runs and the result is `{"skipped":true,"reason":…,"selection":…}`.
