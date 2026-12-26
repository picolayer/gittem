# Hub API reference

The hub (`gm hub`) serves the web GUI and this API on `127.0.0.1:7420` by default. This is the contract the GUI, `gm mcp` and `gm wait` use. For what each feature is for, see the [guide](../README.md#start-here). For the agent-facing tools built on top of this API, see [mcp.md](mcp.md).

## Auth

Every `/api/*` route needs the hub token in the header `Authorization: Bearer <token>`.

URLs end up in logs, so `?token=<token>` works for two routes only, those a browser opens without being able to set a header: `GET /api/events` (`EventSource`) and `GET /api/nodes/connect` (a WebSocket; nodes of gm 0.1 connect this way). Prefer the header there too. Every other route answers `401` and says to use the header.

How the GUI gets the token:
1. The hub prints a URL like `http://127.0.0.1:7420/?token=...`.
2. On first load, the GUI saves the token to `localStorage` and removes it from the URL.
3. If any request returns `401`, the GUI shows a screen where the user can paste the token.

## Types

```ts
type NodeKind = "laptop" | "desktop" | "server" | "cloud";

interface Node {
  id: string;            // stable id (derived from name)
  name: string;          // e.g. "my-laptop", "mac-mini", "cloud-1"
  kind: NodeKind;
  status: "online" | "offline";
  hostname: string;
  os: string;            // "macOS 27.2", "Debian 12"
  arch: string;          // "aarch64", "x86_64"
  cpus: number;
  mem_total_mb: number;
  cpu_usage: number;     // 0-100
  mem_used_mb: number;
  load: number;          // 1-min load average
  disk_total_mb: number; // disk holding the node's gittem data
  disk_used_mb: number;
  gittem_used_mb: number;// size of gittem's folder on this node (caches, snapshots, coverage, logs)
  gittem_cpu: number | null;    // gittem's own processes: percent of the machine's CPU; null = not reported
  gittem_mem_mb: number | null; // and their memory
  tools: string[];       // detected: git, cargo, node, pnpm, python3, uv, go, docker
  agents: string[];      // detected coding agents: claude, codex, opencode, gemini
  workdir: string | null;// where jobs run; null = jobs sync a repo snapshot from the hub
  version: string;
  connected_at: number;  // ms epoch
  last_seen: number;     // ms epoch
  running_jobs: number;
  labels: string[];
  hub: boolean;          // the hub runs on this machine
  runs_jobs: boolean;    // a gm node is connected; false for a hub's machine without one
}

type JobStatus = "queued" | "running" | "succeeded" | "failed" | "cancelled";

interface Job {
  id: string;
  command: string;
  node_id: string;
  node_name: string;
  placement: "auto" | "manual";
  placement_reason: string;  // human-readable, e.g. "auto: mac-mini is idle, always-on and has cargo"
  status: JobStatus;
  exit_code: number | null;
  created_at: number;
  started_at: number | null;
  finished_at: number | null;
  sync: boolean;             // job ran in a repo snapshot synced from the hub
  log_lines: number;
  project: string | null;    // project id the job ran in
  project_name: string | null;
  // Affected-tests jobs only: what the change selected (tests = paths run; 0 on a full-suite run).
  selection?: { base: string | null; base_sha: string | null; rev: string | null; changed_files: number; tests: number; tests_total: number; full_suite: string | null; uncovered: number; unfollowed: string[]; analyze_ms: number };
}

interface Project {
  id: string;              // slug, e.g. "acme-api"
  name: string;
  path: string;            // canonical folder on the hub's machine
  added_at: number;
  default: boolean;        // the --repo project, else the first one
  status: "pending" | "indexing" | "ready" | "error";
  error: string | null;
  error_at: number | null; // when it was first seen to be in error, unix ms
  gone: boolean;           // its folder isn't there: moved, deleted or on a drive that isn't connected
  summary: CodeSummary | null; // same shape as GET /api/code/summary
}

interface JobLogLine { seq: number; stream: "stdout" | "stderr" | "system"; text: string; ts: number; }

interface Symbol {
  id: string;
  name: string;
  kind: string;          // function, method, struct, enum, trait, impl, class, interface, type, module, const
  lang: string;          // rust, python, typescript, tsx, javascript, go
  path: string;          // repo-relative
  line: number;          // 1-based
  end_line: number;
  container: string | null; // enclosing type/impl/class name
}
```

## Routes

| Method | Path | Returns |
|---|---|---|
| GET | `/api/hub` | `{ name, version, pid, repo: { path, name } \| null, projects: Project[], default_project: string \| null, started_at, token_hint }` (`repo` is the default project) |
| GET | `/api/projects` | `{ default: string \| null, projects: Project[] }` |
| POST | `/api/projects` | body `{ path: string, name?: string }` → `201 Project` (indexing starts in the background). `400 { error }` if the path is not absolute, doesn't exist, is a file, or is `/` or the home folder itself; `409 { error }` if already added. `~/` is expanded. |
| DELETE | `/api/projects/:id` | `Project`. Only forgets the project; never touches files. |
| POST | `/api/projects/:id/reindex` | `Project` after reindexing |
| GET | `/api/rules?project=` | `RulesReport`: agent instruction files, per-agent coverage, findings, unified rules (see below) |
| GET | `/api/checks?project=&cwd=&mode=tree\|change&base=` | `CheckReport`: runs the enforced rules in `gittem.toml` (see below). With `cwd`, in the checkout or worktree that holds that folder; `400` when no project of this hub holds it, or for another mode. |
| GET | `/api/contracts?project=` | `{ project, contracts: { path, format, size }[], work: { path, label, main, base, changes, notes }[] }`: the project's API, schema and event files, and per checkout what its change [breaks](checks.md#breaking-changes-to-contracts). A change is `{ path, line, format, name, what, level: "breaking" \| "unclear", breaks: "readers" \| "writers" \| "both", fix, reach, also, users: { path, line, sure, worktree? }[], accepted? }`, as in `contracts` of a `CheckReport` |
| GET | `/api/generators?project=` | `{ generators: { name, run, dir, from, inputs, outputs, after, status, why? }[], error }`: the [generators](config.md#generate) in the order they run. `status` is `current`, `needed` or `cannot`; `error` says what is wrong with the file, or a cycle |
| GET | `/api/checks/known?project=` | `{ known: { id, count, files: [path, count][], trend: [ms, count][] }[] }`: the [known violations](checks.md#known-violations) each check has left, and its record's history in git, oldest first |
| POST | `/api/checks/run` | body `{ project?, cwd?, mode?, base? }` → `CheckReport`, and sends a `checks` event |
| GET | `/api/mcp?project=` | `McpReport`: MCP servers configured per agent. Env and header **values are never returned**, only names. |
| GET | `/api/nodes` | `Node[]` (online first), with the hub's own machine |
| DELETE | `/api/nodes/{id}` | Forgets an offline node → `Node`; `409` while it is online. It is back when it connects again |
| GET | `/api/jobs` | `Job[]` (newest first) |
| POST | `/api/jobs` | body `{ command: string, node: "auto" \| <node id>, sync?: boolean, project?: string, stage?: string }` → `Job`, or `400 { error }`. `stage` runs the command through `gm run --stage`. A request with an `x-gittem-agent: <name>` header (sent by `gm mcp` and agent-run `gm` commands) is an agent's: the `Job` carries `agent`, and the node runs it under agent rules for secrets (see [secrets](../guide/secrets.md#jobs-and-local-services)). The job runs in the node's `--workdir` only if that is the project's path; otherwise the node syncs the project into `~/.gittem/node/<name>/snapshots/<project>` with `/api/repo/sync` (only changed files move; files deleted on the hub are deleted on the node). `git` commands need a node whose workdir is the project. With `affected: true` (or `{ base?, depth? }`) the hub runs [change impact](#change-impact-apicodechanges) on the project and the job runs only the affected tests: `command` is then optional, a template where `{tests}` becomes the selected paths (e.g. `uv run pytest -q {tests}`); without it the suggested commands run in turn. The `Job` carries `selection`. When nothing is affected no job is created: `200 { skipped: true, reason, selection }`. |
| GET | `/api/jobs/:id?wait=` | `{ job: Job, logs: JobLogLine[] }`. With `wait=N` (seconds, max 60) the request is held until the job finishes or N seconds pass (long-poll). |
| POST | `/api/jobs/:id/cancel` | `Job` |
| GET | `/api/code/summary` | `{ repo, files, symbols, edges, languages: Record<string, number>, indexed_at, duration_ms, commit, branch, unparsed: Record<why, number>, reparsed }` (`reparsed`: files parsed by the last build; reindex re-parses only files whose size or mtime changed. `commit` and `branch`: the checkout's when the build began. `unparsed`: files of a language the index knows that it left out, by why: `over 8 MB`, `generated`, `minified`, `not UTF-8 text`, `didn't parse`) |
| GET | `/api/code/files` | `{ path, lang, symbols, lines, fan_in, fan_out }[]` |
| GET | `/api/code/file?path=` | `{ path, lang, content, symbols: Symbol[] }` |
| GET | `/api/code/symbols?q=&limit=` | `Symbol[]` (fuzzy by name; empty q = top symbols). Symbol ids are stable across reindexes (a hash of path, container, name and kind). A query of several words that matches no name returns the best symbols from `/api/code/explore`. |
| POST | `/api/context` `{ moment, cwd?, path?, prompt?, symbols?: { name, container? }[], session?, agent?, project?, budget?, repeat?, reset?, command?, output?, failed?, effects?, pattern?, paths?, kinds?, agent_id?, all_done? }` | `{ moment, project, items: { key, kind, text, reason }[], cut: string[], repeated, deny?, block?, text, ms }`: what an agent gets at a moment (`session_start`, `compacted`, `prompt`, `read`, `edit`, `edited`, `search`, `tests`, `tested`, `failed`, `stop`; see [`context`](mcp.md#context)), or `did`: after a shell command that may have written files or made or undid something outside the repository (its `effects`, recorded in the [side-effect ledger](#side-effects-apieffects)). `failed` is a shell command that exited with an error (`command`, `output`): [the one thing that helps](../guide/context.md#when-a-command-fails), and what `did` answers. The boolean `failed` says how the command of a `tested` or `did` ended; left out, it isn't known. For `did`, `tested`, `failed` and `stop`, the files the checkout changed since the session's last answer count as the session's edits, a commit made since included; `did` answers what `edited` would for them, and nothing when none changed. The project and checkout come from `cwd` or the absolute `path`, worktrees included. `symbols` are the ones an edit touches. Within a `session` an item is given once unless its text changes; `repeat` gives everything, and `reset` (after a compaction) forgets what the session was given. `deny` is set for an edit to a generated file, `block` before stopping when something is left; `text` is the message for the agent. Each answer is added to the ledger, kept in memory and in `context-ledger.jsonl` next to the hub's state. |
| GET | `/api/notes?cwd=&path=&project=` | `{ notes: { note: { id, anchor, also?, kind, status?, watch?, fingerprint?, sketch?, at?, author?, created?, text }, state: { id, anchor, state: "current" \| "moved" \| "changed" \| "orphaned", moved_to?, path?, line?, end_line?, why, places? } }[], errors: string[], repeated: { lessons: string[], shared: string[], rule, check? }[] }`: the [notes](../guide/agents.md#notes) of the checkout holding `cwd`, all or those for `path`, each resolved against the checkout's files. A note on a pattern, a table or the like has `places`: `{ total, files, at: { path, line }[] }`, with the first 20; `line` is 0 for a whole file. `repeated` groups lessons with the [same cause](../guide/context.md#lessons-from-incidents), by note id, with the rule to make of them and a draft check when a machine can verify it. |
| GET | `/api/why?cwd=&anchor=&project=` | `{ anchor, lines: { path, start, end } \| null, history_of, uncommitted, notes: { id, kind, anchor, relation: "on it" \| "inside it" \| "around it", proposed, text, file }[], commits: { commit, date, author, subject, body, pr, url }[], docs: { doc, lines, names }[] }`: why code is like it is (the MCP [`why`](mcp.md#why) tool). `anchor` as for notes. Commits are the last 12 that changed its lines (or the file's or folder's), with the pull request number a subject names and its URL when the origin is on GitHub. `400 { error }` for an anchor that doesn't resolve. |
| POST | `/api/edit` `{ cwd?, project?, action, anchor?, code?, new_name?, preview? }` | `{ path, action, lines, warnings, text }` for `replace`, `insert_before`, `insert_after` and `delete`; `{ action: "rename", preview, server, files, changes, text }` for a rename, which writes nothing; `{ action: "apply", files, text }`. Edits code by its anchor (the MCP [`edit`](mcp.md#edit) tool). `400 { error }` when it's refused: the anchor is a file or folder, the edit would leave the file unparsable, the file is generated, the code is still used (with its uses), there's no language server for a rename, or a file changed since the preview |
| POST | `/api/notes` `{ cwd, anchor, text, kind?, watch?, dry_run?, broad?, project? }` | `{ note, file, places }`: writes a note in that checkout's `.gittem/notes/`. `anchor` as in `gm notes add`, `path:LINE`, patterns and `table:NAME` and the like included. `dry_run` answers `{ anchor, places }` and writes nothing. A pattern that matches nothing is refused unless `kind` is `rule`, and one in more than 200 files without `broad`. A request with `x-gittem-agent` writes it as `proposed`, with the agent as author. `400 { error }` for an anchor that doesn't resolve. |
| POST | `/api/notes/check` `{ id, write?, cwd?, project? }` | `{ id, yaml, violations, files, advice, written }`: the [check](checks.md) that would enforce the note `id`, and what breaks it today. `write` adds it to `gittem.toml` with `enabled = false`. `400 { error }` for a note that isn't on a pattern, or that has a check already. |
| GET | `/api/context/ledger?session=&limit=` | `{ entries: { ts, session, agent, cwd, project, moment, path, items: { key, kind, chars, reason }[], cut, repeated, chars, deny, block, ms }[] }`: the last `limit` (default 100, at most 2,000), oldest first. |
| POST | `/api/code/explore` `{ q, project?, limit?, budget?, tests? }` | `{ terms, files: { path, score, why[], symbols: { id, name, kind, line, end_line, container, sig }[] }[], code, not_found, confidence: { level: "high" \| "medium" \| "low", why }, ms, index: IndexReport & { files } }`: the files for a question or an issue, best first ([`explore`](mcp.md#explore)). `budget` > 0 adds the best symbols' code from the hub's copy. `confidence` is `low` when nothing stands out, and its `why` says what to try. |
| GET | `/api/code/references/:id?limit=&all=` | `{ symbol, total, unlinked, references: { path, line, col, snippet, in_symbol, in_id, linked }[], elsewhere }`. Uses of the name, linked ones (files importing the definition's file) first; `all=true` includes unlinked same-name matches |
| GET | `/api/code/map?dir=&budget=&tests=` | `{ map }`: the most-depended-on files under `dir` with their main symbols' signatures, as text within `budget` bytes |
| GET | `/api/code/ast?pattern=&lang=&path=&limit=&tests=` | ast-grep structural search: `{ total, files_matched, files_scanned, files_considered, languages, matches: { path, line, end_line, text, vars }[], not_valid_in, ms }` |
| GET | `/api/code/symbols/:id` | `{ symbol, total_references, references: { path, line, col, snippet }[] (first 200), impacted_files: string[], elsewhere: { spelled?: { name, uses }, routes?: { route, uses }[], framework? } \| null }`. `elsewhere` has the uses without its name: under another language's spelling, and by the path of a route it handles; `uses` are `{ path, line, snippet }[]` |
| GET | `/api/deps?rescan=` | `DepsInventory` (see [Dependencies](#dependencies-apideps)). Answers from the lockfiles at once; registry facts arrive in the background (`enrichment.status: "running"`, then a `deps` event). |
| GET | `/api/deps/package?purl=` | `{ component, class_label, findings, other_versions, releases: { total, versions[] } \| null, project_license }`: one package, with its release history (fetched on demand, cached 1 h) |
| GET | `/api/deps/sbom?format=cyclonedx\|spdx` | The SBOM as a JSON attachment (CycloneDX 1.6 or SPDX 2.3) |
| GET | `/api/design` | `DesignSystem` (see [Design system](#design-system-apidesign)): per UI app, libraries, tokens, components with variants and usage, `preview_url` while a gallery runs |
| GET | `/api/design/guide?app=&component=` | `{ markdown, checks, existing }`: DESIGN.md for agents and the checks that enforce it; with `component`, `{ components: [...] }` |
| POST | `/api/design/guide` | Writes `DESIGN.md` at the project root (409 if a hand-written one exists) |
| POST / DELETE | `/api/design/preview?app=` | Starts (`{ url, startup_ms }`) or stops the live component gallery of one app |
| GET | `/api/code/changes?base=&rev=&depth=&sources_only=&mentions=&cwd=&deploys=` | `ImpactReport` (see below): changed symbols, impacted files, tests to run and commands. With `cwd`, for the change in the checkout or worktree that holds that folder. With `deploys=true`, also `deploys`: the deployables the change ships in ([`gm deploy`](cli.md#gm-deploy)) |
| GET | `/api/code/graph` | `{ nodes: { id, lang, symbols, fan_in }[], edges: { source, target, weight }[] }` (file-level dependency graph) |
| POST | `/api/code/reindex` | summary |
| GET | `/api/repo/snapshot?project=` | `.tar.gz` of the whole project (legacy; nodes use `/api/repo/sync`) |
| POST | `/api/repo/sync?project=` | body `{ base?: manifestId, have?: Record<path, hash>, dirty?: string[] }` → `.tar.gz` of the files that differ, whose last entry `.gittem-sync-meta.json` holds `{ manifest, files, deleted, total, full }`. `409 { need: "have" }` when the hub doesn't remember `base` (e.g. after a restart): resend with `have`. |
| GET | `/api/worktrees?project=` | Worktrees, see [Worktrees](#worktrees-apiworktrees) |
| POST | `/api/worktrees` | Make a worktree, see [Worktree lifecycle](#worktree-lifecycle) |
| GET | `/api/code/elsewhere?name=&path=&project=` | `{ uses: [{ where, at }] }`: who uses `name` where the checkout at `path` can't show it: other worktrees and open pull requests whose changes start using it, and the target branch since the checkout branched (`at` is `path:line`) |
| GET | `/api/conflicts?project=&paths=&here=&summary=` | Conflict report, see [Conflicts](#conflicts-before-they-happen-apiconflicts). With `summary=true`, only per-work risk counts (about 10 KB instead of about 500 KB on the monorepo) |
| GET | `/api/attention?project=` | Counts of what needs attention across features, for Home and the sidebar. See [Attention](#attention-apiattention) |
| GET / POST | `/api/inbox` | What needs the person, and marking it read, done or snoozed. See [Inbox](#inbox-apiinbox) |
| GET / POST | `/api/feedback` | What was reported about gittem, or a new report. See [Feedback](#feedback-apifeedback) |
| GET / POST | `/api/watches?project=` | List watches and recent events, or add one. See [Watches](#watches-wake-an-agent-when-something-happens-apiwatches) |
| DELETE | `/api/watches/:id` | `{ removed: id }`, or `404` |
| GET | `/api/watch/events?watch=&since=&wait=` | Long-poll for a watch's events (`wait` up to 600 s) |
| GET | `/api/ready?pr=&branch=&project=` | Whether a pull request is [ready to merge](cli.md#ready-to-merge): `title`, `detail` and `verdict` (`state`: `ready`, `waiting`, `blocked`, `merged` or `closed`; `done`, `waiting`, `blockers`, `threads`, `skipped`, `notes` (worth a look, holding nothing up), `definition`, and `github`: `{ merge_state, can_merge, meaning }`, GitHub's own merge state and what it means here, or null). `verdict` is null when the branch has no pull request |
| GET | `/api/forge?project=&refresh=` | GitHub mirror, see [GitHub](#github-apiforge) |
| GET | `/api/ci/failure?run=&branch=&pr=&project=&cwd=` | Why a CI run failed, see [Why CI failed](#why-ci-failed-apicifailure) |
| GET | `/api/ci/report?days=&project=&cwd=` | Where the time goes between push and merge, see [CI wait report](#ci-wait-report-apicireport) |
| GET | `/api/ci/times?run=&days=&project=&cwd=` | Where CI runs' time goes, by job, and uneven shards, see [CI run times](#ci-run-times-apicitimes) |
| GET | `/api/ci/check?project=&cwd=` | Gaps in the workflow files, see [Gaps in CI](#gaps-in-ci-apicicheck) |
| GET | `/api/ci/escapes?days=&project=&cwd=` | Failures on the default branch that the merged PRs' checks missed, and why, see [Escapes](#escapes-apiciescapes) |
| GET | `/api/ci/flaky?days=&project=&cwd=` | Tests that failed in CI and passed on a re-run of the same commit, see [Flaky in CI](#flaky-in-ci-apiciflaky) |
| GET | `/api/ci/quarantined?project=&cwd=` | `{ tests: { test, owner, issue?, since?, why? }[], from }`: the [quarantined tests](cli.md#gm-ci-quarantine) as the default branch has them (a branch can't quarantine its own failures); `from` is the revision read, or why none could be |
| GET | `/api/changelog?path=&project=` | `{ pending: { entries, invalid, bump }, check: { ok, problems, entries, draft, bump, changes } \| null, check_error? }`: the [changelog](../guide/changelog.md) entries waiting for the next release (`gm changelog pending`), and whether the change in the checkout holding `path` has the entry it needs (`gm changelog check`). Each entry is `{ id, type, breaking, scope, text }`; `changes` counts its changes to the public surface |
| GET | `/api/docs/check?project=` | The architecture docs checked against the project's code index (`gm docs check`, whole project, never fixing): `{ docs, records, broken: { doc, line, kind, text }[], undocumented: { name, kind, root, files }[], units, problems, note }` |
| POST | `/api/verify` | Run `gm verify` on a worktree's committed tree, as the hub, and keep the signed result, see [Verified results](#verified-results-apiverify-apiverified) |
| GET | `/api/verified?cwd=&rev=` | The kept result for a commit, whether its signature checks out, and who signed it |
| GET | `/api/base-impact?cwd=` | What a rebase onto the default branch would bring to the worktree at `cwd`, see [the base moved](../guide/in-flight.md#the-base-moved-does-it-matter) |
| GET | `/api/services?project=` | System map, see [Services](#services-apiservices) |
| GET | `/api/comments?project=&path=` | Comment analysis, see [Comments](#comments-apicomments) |
| GET | `/api/deadcode?project=` | Unused code, see [Dead code](#dead-code-apideadcode) |
| GET | `/api/context-quality?project=` | Context quality score, see [Context quality](#context-quality-apicontext-quality) |
| GET | `/api/nodes/connect` | WebSocket that nodes (`gm node`) connect to. Not for clients. |
| GET | `/api/events` | SSE stream |

Every `/api/code/*` route and `/api/repo/snapshot` take an optional `?project=<id>`; without it they use the default project, so clients older than projects keep working. Unknown project → `404`, no projects → `503`, and `410` for a project whose folder is gone, with where it was.

Projects persist in `$GITTEM_HOME/hub-projects.json` (`GITTEM_HOME` defaults to `~/.gittem`). `gm hub --repo PATH` adds PATH as a project if needed and makes it the default.

Each SSE event has a name and a JSON payload:

| Event | Payload |
|---|---|
| `node` | `Node` (any change, including going offline) |
| `node_removed` | `{ id }` |
| `job` | `Job` |
| `job_log` | `{ job_id, line: JobLogLine }` |
| `code` | the summary plus `project` (id), sent after a reindex |
| `project` | `Project` (added, indexing started/finished/failed, became default) |
| `project_removed` | `{ id, default }` (`default` is the new default project id) |
| `checks` | `{ project, mode, ok, summary, checked_at }`, sent after `POST /api/checks/run` and after each reindex of a project that has a checks file |
| `deps` | `{ project, status, vulnerable }` when registry lookups finish, or `{ project, status: "failed", error }` |
| `worktree` / `worktree_removed` | a worktree changed or went away |
| `worktree_lifecycle` | gittem made, removed or restored a worktree, put one back to a snapshot, or rebuilt the template |
| `conflicts` | the conflict report summary for a project, after each pass |
| `watch` / `watch_removed` | a watch was added (the watch) or removed (`{ id }`) |
| `watch_event` | an event fired for one or more watches |
| `effects` | `{ project }`: an agent's command left something behind, or an entry was closed |
| `feedback` | `{}`: a [report](#feedback-apifeedback) was made, or marked done or open |
| `inbox` | `{ open, unread, urgent, snoozed }`: the [inbox](#inbox-apiinbox) changed |
| `settings` | `{ project }`: `gittem.toml` or something in `.gittem/` changed in one of the project's checkouts; `project` is null when it is the person's own settings |
| `secrets` | `{ project }`: its secrets were used or changed, from the shell included |
| `extensions` | `{}`: an extension was called, trusted or changed |

## Change impact (`/api/code/changes`)

Also behind `POST /api/jobs` with `affected`, `gm test --affected [--cmd "… {tests}"] [--plan --json]` on the command line, and the MCP `run_job` tool's `affected` flag. A run is the **full suite** (`full_suite` says why; `{tests}` becomes empty so the runner uses its own defaults) when a root file that can affect any test changes (lockfiles, `pyproject.toml`, `package.json`, `Cargo.toml`, `go.mod`, pytest/tox config), or when the selection covers every test file of the suite (the folders in pytest's `testpaths`, or else the whole repository).

A `conftest.py`, changed or reached by the change, stands for:
- **its whole folder** when a `pytest_*` hook, an autouse fixture or module-level code reaches the change, or when it is new;
- **the tests that use its fixtures** that reach the change, and fixtures built on those, otherwise;
- **nothing** when only its imports do.

Diffs the working tree against the base (`base`, default the base branch as in [`gm`](cli.md#the-base-branch), merge-base with HEAD; untracked files count as added) or one commit (`rev`, against its parent; `A..B` for what B changed since A), then:

1. **Changed symbols**: each changed line belongs to the innermost function, method or class around it, so a one-line change in a method is that method's, not its class's or its file's. Comment, docstring and blank lines change no code. A removed symbol counts (its users break). A changed constructor or special method (`__init__`, `__eq__`) stands for its class. The set is closed over the file's own symbols that use them (a function calling a changed helper counts as changed). A changed line of module-level code, which runs on import, makes the whole file count.
2. **Impacted files, depth 1**: files using a changed symbol's name. Names with more than 3 definitions only count in files that already depend on the changed file, and a file that defines the name itself uses its own. Test files that name a changed file by path, or are named after it (`test_pricing.py`), are impacted too; for a module-level change, so are tests that mention its dotted import path or distinctive file name. So are test files that mention a distinctive string from the changed lines, such as an option or a key (`"max_warnings"`), when at most 12 test files do (`mentions=false` turns both off). Mentions in comments don't count.
3. **Contracts**: only the GraphQL resolvers and HTTP routes the change touched (a changed line is in them, or they call a function changed directly) link to their consumers in other files and languages, and in each consumer only the code that names the operation or route carries it on.
4. **Depth 2+** (`depth`, 1 to 6; by default 2, and on to 5 for as long as no more than 40 test files, or a sixth of the suite, are reached; `further` counts the rest): the change travels by symbol, not by file. In an impacted file, only the functions and classes that contain a use carry it on, by their own names; a use in module-level code carries every name the file defines. Test infrastructure (helpers, builders, fake servers: test code a runner doesn't collect) carries it on to the tests using it, one hop past `depth`.
5. **Tests**: changed test files plus impacted ones that a runner collects (pytest's `python_files`, default `test_*.py`, `*_test.py` and Django's `tests.py`; `*.test.*`, `*.spec.*` and `__tests__/` for JS, and in a Playwright suite's `testDir` what its `testMatch` names; `*_test.go`; C# test classes), and tests named after a changed or impacted module. **packages**: the nearest `Cargo.toml` / `package.json` / `pyproject.toml` / `go.mod` / `.csproj` of each changed or impacted file; **commands**: `pytest <tests>`, `dotnet test` filtered to the selected classes, a JS package's test script with its selected files when the script is one vitest or jest command (else the whole package, and its `why` says so), the test command of each affected Cargo or Go package, or the project's own (`test.commands` in [project settings](cli.md#project-settings)).

Each selected test has a **reason chain** in `reasons` (`api/schema.py:order_status → tests/ops.py:STATUS_QUERY → tests/test_status.py`), each command a `why`, and a full-suite decision names what reached it. `shortlist` names the 5 most relevant tests (changed tests, then the most directly reached, tests named after the change first) with commands that run just them, pytest by node id where only some of a file's tests use the change. `estimate` counts the test files and test cases selected against the suite's, and once gittem has recorded runs that print their time and test count (pytest, cargo test, vitest, jest), gives `seconds`: the selection's tests at the recorded time per test, with `seconds_from` saying what that rests on.

With `rev`, a commit that isn't what's checked out (or with uncommitted changes) is traced through an index of the commit's own tree, read from git; `graph` says which tree the graph came from. Changed files in languages the index doesn't parse are listed in `uncovered`, except vendored and built files (build folders, `.xcframework` bundles, Carthage and CocoaPods checkouts, `.gitattributes` `linguist-vendored` or `linguist-generated`, `test.vendored`), which are in `vendored`.

`deploys=true` adds `deploys`, the deployables the change ships in, those it edits first: `{ id, name, kind, deploy, root, why: "changed" | "uses" | "includes", files, files_total }` (see [`gm deploy`](cli.md#gm-deploy)). It reads the repository's deployables, so it is off by default.

`sources_only=true` ignores changes to test files (used to evaluate selection on history: [`bench/impact_real.py`](../../bench/impact_real.py)).

```ts
type ImpactReport = {
  git: boolean; base?: string; base_sha?: string; base_note?: string; rev?: string; depth: number
  graph: string // which tree the code graph came from
  tree?: string // the commit, when the graph is a commit's own tree
  changed: { path: string; status: "added" | "modified" | "deleted"; ranges: [number, number][]; symbols: { id: string; name: string; kind: string; line: number }[]; test: boolean }[]
  impacted_total: number
  impacted: { path: string; depth: number; via: string; from: string; uses: string; test: boolean }[]   // closest first, max 300
  tests: string[]; tests_total: number
  reasons: Record<string, string> // test → its reason chain
  infrastructure: string[] // test code reached that is not a test itself
  packages: { dir: string; kind: "cargo" | "npm" | "python" | "go" | "dotnet" | "dotnet-test"; name?: string; command?: string; changed: number; impacted: number }[]
  commands: string[]
  plan: { command: string; package?: string; tests: string[]; why: string }[]
  shortlist: { tests: { path: string; ids?: string[]; why: string }[]; commands: string[]; more: number }
  estimate: { files: number; tests: number; suite_files: number; suite_tests: number; percent: number; seconds?: number; seconds_from?: string }
  full_suite: string | null // why the whole suite should run, if it should
  uncovered: string[] // changed code in languages gittem doesn't trace to tests (Swift, Java, ...)
  unfollowed: string[] // changes whose users couldn't be told, each with why: having no tests for them isn't an answer
  depth: number // how far the change was followed
  further?: { tests: number; depth: number } // test files past that, not in `tests`, and the depth that selects them
  loaded: number // test files that load a changed Python, JavaScript or TypeScript file, directly or through others, and aren't in `tests`: no use of what changed was found
  vendored: string[] // changed files that aren't the project's own code
  contract_links: { from: string; to: string; via: string }[]
  duration_ms: number
}
```

## Dependencies (`/api/deps`)

Shown on the **Dependencies** page (`/dependencies`).

One inventory of every third-party package the project's lockfiles pin: `uv.lock`, `requirements*.txt` (pinned `==`), `Cargo.lock`, `pnpm-lock.yaml`, `package-lock.json`, NuGet `packages.lock.json`, `go.sum` (+ `go.mod` for direct). `yarn.lock`, `poetry.lock` and others are listed in `unsupported`. The same package pinned by several lockfiles is one component (`lockfiles` lists them). Workspace, path and git packages (your own code) are not components.

- **direct / dev**: required by one of the project's own packages; dev-only when reachable only from dev groups / devDependencies.
- **used_as**: what a vulnerability in the package exposes. `runtime`: a runtime dependency in a lockfile outside the prototype folders, so it ships; `dev`: only for development there; `prototype`: pinned only by lockfiles in prototype, example or demo folders (`prototype: true` on the lockfile), or by a workspace lockfile (pnpm's `importers`) only for its packages in those folders, directly or through their dependencies (`prototype_in` names those lockfiles). Folders named `poc`, `prototype(s)`, `example(s)`, `sample(s)`, `demo(s)`, `sandbox`, `playground(s)`, `experiment(s)` or `spike(s)` (or starting with `poc-`) are prototypes unless `prototypes` under `[deps]` in `gittem.toml` lists them instead. `dev_in` names the lockfiles where it's dev-only when others use it at runtime; `summary.vulnerable_used_as` counts the vulnerable packages by `used_as`.
- **License**: SPDX expression, from the lockfile (npm), the installed metadata (`.venv` dist-info, `node_modules`: the `license` field, else the package's LICENSE, LICENCE or COPYING file), the local Cargo / Go / NuGet caches, else the registry (deps.dev; for a license it calls non-standard, the version's own npm or PyPI manifest). Classes: `public_domain`, `permissive`, `weak_copyleft` (LGPL, MPL, EPL), `strong_copyleft` (GPL), `network_copyleft` (AGPL), `restricted` (SSPL, BUSL, FSL, Elastic, PolyForm, CC-BY-NC), `unknown`. An OR picks the least restrictive choice, an AND the most.
- **License findings** (`findings`) check each package against the project's license (LICENSE file, `Cargo.toml`, `pyproject.toml` or `package.json`; none means all rights reserved) and `[licenses]` in `gittem.toml`:

```toml
# gittem.toml
[licenses]
project = "MIT" # if no LICENSE file says it
distribution = "distributed" # distributed (default) | saas | internal
allow = ["MIT", "Apache-2.0", "BSD-3-Clause", "ISC"] # optional: anything else is an error
deny = ["AGPL-3.0-only"]
ignore = ["some-package"] # reviewed exceptions (names or purls)
```

  Errors: strong copyleft in a non-GPL project that ships (warning for `saas`, info for `internal`), network copyleft anywhere but an AGPL project, restricted terms, denied or not allowed licenses. Warnings: unknown licenses, LGPL in shipped code. Dev-only packages are one step softer. This is guidance, not legal advice.
- **Registry facts** (online, public-registry packages only, never your private ones): `published_at`, `latest`, `deprecated`, `repo` from [deps.dev](https://deps.dev); `vulns` from [OSV](https://osv.dev), matched to the exact version, with the fix for the installed version's range (`fixed`). Cached on disk under `~/.gittem/cache/deps/`, refreshed after 12 h (after 10 min while packages are missing from it). `GITTEM_OFFLINE=1` turns lookups off. `summary.public` counts the packages that can be looked up, `advisories_unchecked` and `registry_unchecked` those without an answer (yet): `vulnerable`, or `outdated` and `deprecated`, don't include them. Such a component has `advisories_checked: false`.
- CLI: `gm deps [--offline] [--json] [--check [--fail-on high]]` (exit 1 on license errors or vulnerabilities at or above `--fail-on`), `gm sbom --format cyclonedx|spdx [-o file] [--offline]`. MCP: `dependencies { name?, filter? }`.

```ts
interface DepComponent {
  purl: string; ecosystem: "pypi" | "npm" | "cargo" | "golang" | "nuget"; name: string; version: string
  direct: boolean; dev: boolean; public: boolean; lockfiles: string[]; required_by: string[] // "(project)" = your own packages
  used_as: "runtime" | "dev" | "prototype"; dev_in?: string[]; prototype_in?: string[]
  hash?: [alg: string, hex: string]; license?: string; license_class: LicenseClass; license_source?: string
  published_at?: string; latest?: string; latest_published_at?: string; deprecated?: string; repo?: string
  vulns?: { id: string; aliases: string[]; summary: string | null; severity: string | null; fixed: string | null; published: string | null; url: string }[]
}
```

## What an answer may be missing (`x-gittem-index`)

Answers from the code index (`/api/code/file`, `/api/code/symbols`, `/api/code/symbols/:id`, `/api/code/references/:id`, `/api/code/map`, `/api/code/ast`, `/api/code/explore`) carry an `x-gittem-index` header: an `IndexReport` as JSON, with everything outside printable ASCII escaped. `/api/code/explore` also returns it as `index`.

```ts
type IndexReport = {
  state: "current" | "behind" | "unwatched";  // behind: pending or changed files, or a build running
  root: string;                    // the checkout the index is of
  commit: string | null; branch: string | null;  // its HEAD when the build began
  indexed_at: number; age_ms: number;
  watching: boolean;               // whether the hub watches the checkout for edits
  reindexing: boolean;
  pending: { total: number; files: string[] };   // code files changed after the last build began; files cited by the answer first, up to 10
  changed: string[];               // files the answer cites whose size or mtime on disk differ from what the index read
  unparsed: {
    total: number; by_reason: Record<string, number>;   // as in /api/code/summary
    here_total: number;
    here: { path: string; why: string }[];   // up to 10: under the answer's folder (map, ast), or else in the languages of the files it cites, generated files left out
  };
};
```

## Daemon: watching, not rescanning

The hub watches every project and its git worktrees (FSEvents / inotify). A change that isn't
ignored (`.gitignore` files at any depth, node_modules, build output) reindexes the project once
writes go quiet: 0.15 s after a save (up to three file events), 0.8 s after a larger burst such as
a checkout, and 5 s at most while one goes on. Agent rules, MCP configs, the checks run,
the design system and the services map are recomputed with the index and served from it, so
`/api/rules`, `/api/mcp`, `/api/checks`, `/api/design` and `/api/services` never scan on a
request. A `code` event tells open pages to re-read.

One build of a project runs at a time, and a later one starts from the earlier one's result. When
the hub starts watching a checkout whose index was built before the watch, it reindexes once, so
edits made in between aren't missed.

## Stale and inconsistent agent context (in `/api/rules`)

`GET /api/rules` also checks every instruction file (CLAUDE.md, AGENTS.md, rules dirs, Claude
commands and skills) against the repo and adds findings of these kinds:

- `stale`: paths that don't exist (gitignored and generated paths are skipped); commands
  whose package.json script, make target, just recipe or Python tool doesn't exist; function
  names (`name()`, or imported in a code block) that no file in the index contains; standing files
  unchanged for 120+ days while 200+ commits landed in what they cover.
- `inconsistent`: a package manager with no lockfile in the repo, a Node/Python/Go/Rust version that
  contradicts `.nvmrc`, `.python-version`, `.tool-versions`, `engines`, `requires-python`,
  `go.mod` or `rust-toolchain`, or files for the same folder that disagree on a version.
- `bloat`: an agent loading over 40 KB of standing instructions every session.
- `silent`: instructions that never reach the agent. A rule limited to paths no file has; a setting
  its agent doesn't read (`globs:` in `.claude/rules`, front matter that isn't valid YAML); an
  `AGENTS.md` that Claude Code passes over because a `CLAUDE.md` in its folder or above doesn't
  import it.
- `hooks`: the commit hooks the repository sets up (pre-commit, lefthook, husky) don't run in this
  checkout: `core.hooksPath` names a missing folder or one without them, they aren't installed, or
  the installed hook needs a program that is gone. The detail ends with the command that fixes it.

Each entry of `agents` says what the agent `reads`, with the documentation that says so (`source`)
and the day it was `checked`.

Each finding lists the lines (`rules[].path/line/text`). The MCP tool `agent_rules` returns them too.

## Comments (`/api/comments`)

Shown on the **Comments** page (`/comments`).

`GET /api/comments?project=` analyzes every comment in the indexed code (computed with the index,
served from cache): comment density, doc coverage of public code (with the most used undocumented
names), TODO/FIXME/HACK/XXX/BUG markers (with owner and issue ref), placeholders left in place of
code ("… rest of the code unchanged", "implement later"), commented-out code blocks, lint and
type-check suppressions by kind and rule (eslint-disable, noqa, type: ignore, ts-ignore,
`#[allow]`, `#pragma warning disable`, nolint…), comments that name functions no longer in the
code, and per-folder totals. `without_tests` repeats the totals without test files. With
`path=` (a folder or file) the analysis covers only the files under it, totals included.

Each suppression is judged against the project's own checker for its file (the tools `gm tools`
resolves, listed in `checkers`): one that checker doesn't read gets `inert` with the reason, and
`suppressions_inert` counts them. Under ty, a mypy-coded `# type: ignore[arg-type]` is inert (ty
reads only a bare `# type: ignore`, and none at all with `respect-type-ignore-comments = false`);
under mypy or pyright, `# ty: ignore[...]` is; under biome, `eslint-disable` is. MCP tool:
`comments {kind?, path?, tests?}`.

## Worktrees (`/api/worktrees`)

Shown on the **Worktrees** page (`/worktrees`).

`GET /api/worktrees?project=` lists every git worktree of the project with: branch, HEAD
subject, ahead/behind the default branch, uncommitted changes (first 50 files), last write
(from the watcher), `active` (written to in the last 2 min), the agent that made it (from its
location: Claude Code, Codex, Conductor, Cursor, Orca, pico, …) and its pull request (open,
draft, merged or closed, looked up by branch name). `dropped` is there when the branch deletes or
rewrites files its base changed since it started ([`gm base`](cli.md#gm-base)). `leaked` lists the [credentials](checks.md#credentials-in-a-change) in its
commits that a remote has, without their values. Updates stream as `worktree` and
`worktree_removed` events. git runs read-only (`GIT_OPTIONAL_LOCKS=0`, `core.fsmonitor=false`).

## Worktree lifecycle

Making, removing and restoring worktrees: see [the guide](../guide/worktrees.md). All take `project=` (query or body), or `repo=<a folder in the repository>` instead. A request with an `x-gittem-agent: <name>` header is an agent's: the worktree is recorded as made by it, and the configuration comes from the remote's default branch.

| Route | |
|---|---|
| `POST /api/worktrees` | body `{branch, base?, path?, no_setup?, project? \| repo?}` → `{path, branch, how, ms, steps:[{name, ok, ms, why, tail?}], port_offset, notes, phases:[[name, ms]]}`. `how` is `copy` (from the template) or `checkout` (plain `git worktree add`). A failed step is in `steps` with `ok: false` and its last lines in `tail`; the worktree is made anyway. |
| `POST /api/worktrees/remove` | body `{path, repo?, force?, delete_branch?, purge?}` → `{path, trash, branch_deleted, notes}`. `path` is the worktree's own folder, not one inside it; with `repo`, a folder in the repository, it can also be a branch or the worktree's name. Stops the worktree's local services first (named in `notes`). `trash` is the id `restore` takes; `null` with `purge`. Uncommitted changes without `force`: `400`. |
| `POST /api/worktrees/restore` | body `{id, project? \| repo?}` → `{path, notes}`. `notes` says so when the branch has moved since the worktree was removed. |
| `GET /api/worktrees/snapshots?path=` | [Snapshots](../guide/worktrees.md#going-back) of a checkout's uncommitted work, newest first: `[{id, at, reason, kind, before?, session?, agent?, branch, head, head_moved, files, differs:[{path, how}], differ, left_out:[{path, why}], stashes:[{oid, message}]}]`. `kind` is `command`, `turn` or `back`; `before` is the command. `differs` is what going back would do, compared now, the first 200 of `differ` files: `how` is `changes`, `returns` or `goes`. |
| `POST /api/worktrees/back` | body `{path, id, files?}`: put the checkout back as the snapshot has it, or only `files` → `{path, id, undo, written, removed, notes}`. `undo` is the snapshot of how it was until then. On another branch, or in the middle of a rebase: `400` with what to do first. |
| `POST /api/worktrees/setup` | body `{path}`: set up a worktree another tool made → the same shape as `POST /api/worktrees` |
| `POST /api/worktrees/stop-services` | body `{path}`: stop the local services running in it → `{stopped:[name]}` |
| `GET /api/worktrees/agents` | `{agents:[{id, name, modes}], runs:[{path, agent, mode, task, started_at, state, exit_code, ended_at, resume}]}`: the coding agents installed on the hub's machine that it can start, and the last run in each worktree. `state` is as for local services; `resume` is the command that opens the session in a terminal, or `null` |
| `POST /api/worktrees/agents` | body `{path, agent, task, mode?, continue?}`: start an agent in a worktree → its run, as above. `mode` is `plan`, `edit` or `auto` (default: the agent's first). `continue` goes on with the session of the last run there. `400` in the main checkout, `409` while an agent is working there, `403` for a request with `x-gittem-agent`: only a person starts agents |
| `POST /api/worktrees/agents/stop` | body `{path}` → `{stopped}` |
| `GET /api/worktrees/agents/logs?path=&since=&last=&wait=` | `{lines:[{seq, at, stream, text}], seq}`: what the agent said and did after line `since`, holding up to `wait` seconds (at most 30) for more |
| `POST /api/worktrees/template?project=` | Bring the template up to date now → `{generation, root, commit, base, built, ms, hashes, steps, how}` |
| `GET /api/worktrees/lifecycle?project=` | `{project, template, trash:[{id, path, branch, head, removed, changed}], steps:[{name, run, dir}], config_from, root, worktrees:[{path, port_offset, by, how, created, ms}], integrations:[{tool, on, file}]}`. `template` is `null` until the first build. `worktrees[].by` and `how` are `null` for worktrees gittem neither made nor set up. |

Each change sends a `worktree_lifecycle` event on `/api/events`.

## GitHub (`/api/forge`)

Shown on the **Pull requests** page (`/pulls`).

`GET /api/forge?project=[&refresh=true]` reads the project's forge (GitHub, from its `origin`
remote; a clone of a local checkout follows that checkout's origin): open and recently
merged/closed pull requests, CI/CD workflow runs, open issues and project boards (open items per
status column). Cached for 60 s and refreshed in the background; every project is read once when
the hub starts. Credentials: `GITHUB_TOKEN`, `GH_TOKEN`, or the `gh` CLI; `auth` says which (`env` /
`gh`), never the token. On failure `error` is set and the last good data is kept; when only the runs can't be read, `error` says so and
the last good runs are kept.

```ts
interface ForgeView { repo: { provider: "github"; host; owner; name; web_url } | null; auth: "env" | "gh" | "app" | null;
  error: string | null; fetched_at: number; duration_ms: number;
  open_pulls: ChangeRequest[]; open_pulls_total: number; recent_pulls: ChangeRequest[];
  runs: PipelineRun[]; issues: Issue[]; issues_total: number; boards: Board[] }
```

Boards need the `read:project` scope (`gh auth refresh -s read:project`); without it the rest works.
MCP: `github {kind?: pulls|runs|issues|boards, q?, project?}`.


## GitHub's request limits (`/api/github`)

`GET /api/github` → `{accounts, apps, text}`: what the hub uses of GitHub's request limits, for each account it reads as, and the GitHub Apps connected to it. Shown on **Settings**.

```ts
interface GithubAccount { id: string; label: string; kind: "person" | "app";
  limits: Record<"core" | "graphql" | string, { limit; used; remaining; resets_at }>;  // as GitHub's last answer gave them
  waiting_until: number | null;            // GitHub refused: nothing is sent until then (ms)
  waiting_for: string | null;              // which limit, or "*" for all of GitHub
  requests: number; unchanged: number;     // since the hub started; "not changed" answers aren't counted by GitHub
  from_cache: number; refused: number; by: [string, number][] }
interface GithubApp { id: number; slug; name; host; owner; personal: boolean; url; added_at: number;
  installed: boolean | null;               // on any repository; null when GitHub couldn't be asked
  install_url; settings_url }              // never the key
```

| Route | |
|---|---|
| `POST /api/github/apps` | `{origin, owner?, personal?, host?, project?, cwd?, extra?}`: start making a [GitHub App](../guide/ci.md#give-the-hub-a-github-app) → `{owner, url}`, a link that works once, within the hour. `origin` is where the person's browser finds the hub; without `owner`, the app is for the owner of the project's repository. 409 when the owner has an app and `extra` isn't set. |
| `DELETE /api/github/apps/{id}` | forget an app and delete its key here → `{removed}` |
| `GET /github-app/new/{state}`, `GET /github-app/created` | the pages the link opens and GitHub returns to. Outside `/api`, without the hub's token: the one-time state in the link stands for it. |

A person's limit is shared with their `gh` and other tools, so `used` includes theirs; `requests` is the hub's alone. MCP: `github {kind: "limits"}`. CLI: [`gm github`](cli.md#gm-github). See [GitHub's request limits](../guide/ci.md#githubs-request-limits).

## Why CI failed (`/api/ci/failure`)

`GET /api/ci/failure?run=` reads why a GitHub Actions run failed. For each failed job (three at most), it gives:
- the step that failed;
- the failing tests, with their assertions and the log lines around them;
- what failed and isn't a test (`broken`), such as a package that didn't build, with its errors; and when no test failed, the errors that stopped the job;
- where the whole log is kept, under `~/.gittem/ci-logs/`, which holds the newest 50 logs.

When the only jobs that didn't succeed are ones no runner picked up, GitHub ends the run as failed although nothing was tried. Then `no_runner` names them, `jobs` is empty, and `text` says to run it again.

Without `run`, it reads the newest failed run on `branch`, or on the branch of PR `pr`, among the newest run of each workflow there. `cwd` picks the project when `project` isn't given. Answers are kept for an hour.

```ts
interface CiFailure { run: number; error: string | null; text: string; no_runner?: string[];
  jobs: { job: string; url: string; step: string | null; log: string | null;
          summary: { tests: string[]; broken?: string[]; text: string; step_lines: number; log_lines: number } }[] }
```

When the newest run of each workflow on the branch passed, only `text` is set and it says so.

## CI wait report (`/api/ci/report`)

`GET /api/ci/report?days=30` reports on the pull requests merged in the last `days` (1 to 90, default 30), as `gm ci report` prints it. Kept for 10 minutes.

A PR's runs are those of its head repository and branch from when it was opened to when it merged. GitHub stops linking runs to a PR once its branch is deleted, and it moves such a run's `updated_at` to that moment. So the end of any run updated after its PR merged, or more than 3 hours after it started, is read from its jobs; a run with no jobs ended when it started. Runs are listed a day at a time, because GitHub returns at most 1,000 for one query, and a day with more is split into halves, down to a quarter of an hour, until every run is read. A PR opened earlier than two weeks before the period gets its branch's runs read separately.

```ts
interface CiReport { report: {
    repo: string; since: string; prs: number; runs_read: number; truncated: boolean; unread: number;
    runs_counted: number; runs_listed: number;  // GitHub's count for the period, and how many were read
    prs_without_runs: number;             // PRs none of whose runs were found: wait_s and runs are null
    wait_median_s: number; wait_p90_s: number; wait_total_s: number; runs_per_pr_median: number;
    prs_with_failure: number; passed_on_rerun: number; merged_while_running: number; merged_while_red: number;
    no_runner: number;                    // runs GitHub ended because no runner picked up a job: counted in no failure here
    no_runner_labels: [string, number][]; // how often each label had none
    base_moves_median: number;            // pushes to a PR's base between its first run and its merge
    prs_updated_from_base: number;        // PRs that merged in or rebased onto the moved base
    runs_after_base_updates: number;      // runs those updates started
    by_author: { author; kind: "person" | "bot" | string; prs; wait_median_s; runs; prs_with_failure }[];
    pulls: { number; title; author; url; wait_s: number | null; open_s; runs: number | null; failed_runs; reruns; merged_while_running; merged_while_red;
             base_moves; base_updates }[];
    workflows: { workflow; runs; failed; duration_median_s; passed_on_rerun }[];
    slowest: { workflow; url; duration_s; job; job_s; job_setup_s; path: string[] }[] };
  text: string }
```

`truncated` is set when fewer runs were read than GitHub counted (`runs_listed` of `runs_counted`): a quarter of an hour still had more than 1,000. A PR none of whose runs were found has `wait_s` and `runs` null, and the medians leave it out (`prs_without_runs`). `unread` counts runs whose end, jobs or earlier attempt weren't read, past 600 GitHub calls of each kind: they count as done by the merge, as failed if GitHub says so, and not as flaky. A failed run's jobs are read only if it took 10 minutes or more, since GitHub waits about 15 for a runner.


## CI run times (`/api/ci/times`)

`GET /api/ci/times?run=ID` reads one run's jobs and their steps. Without `run`, it reads the slowest successful pull request runs of the last `days` (default 14, 1 to 60): up to three per workflow, twelve in all. Kept for 10 minutes.

```ts
interface CiTimesView { times: {
    repo: string; days: number;
    runs: { id: number; workflow: string; url: string; duration_s: number;
            path: string[];                       // the jobs the run waited on, first to last
            jobs: { name: string; conclusion: string; queued_s: number; total_s: number;
                    setup_s: number; test_s: number; other_s: number; on_path: boolean }[];
            shards: { group: string;              // e.g. "test (*/4)"
                      shards: [string, number][]; slowest: string; max_s: number; mean_s: number;
                      setup_mean_s: number; balanced_s: number; saving_s: number;
                      slow_setup?: [string, number, number] }[] }[];   // job, its setup, the median setup
    trends: { workflow: string; group: string; runs: number; uneven: number;
              saving_median_s: number; slowest: [string, number]; slow_setup: number; example: string }[] };
  text: string }
```

`balanced_s` is the longest setup plus an equal share of the shards' time after setup: what the run would wait on them with an even split. `saving_s` is how much sooner that is than the slowest shard. A run counts as `uneven` when that's a minute or more, and `saving_median_s` is the lower median across runs. `slow_setup` names a shard whose setup took at least twice the median and two minutes more.

## Flaky in CI (`/api/ci/flaky`)

`GET /api/ci/flaky?days=30` reads the runs of the last `days` (1 to 90) that passed on a re-run after the attempt before failed, newest first and 80 at most. For each, it reads the failed attempt's failed jobs (three at most) and the failing tests in their logs. Kept for an hour.

```ts
interface CiFlakyView { flaky: {
    repo: string; since: string;
    runs: number;   // runs that failed, then passed on a re-run
    read: number;   // of those, the ones whose logs named failing tests
    tests: { test: string; times: number; jobs: string[]; last: string; url: string }[];
    jobs: [string, number][] };   // failed then passed, no test named
  text: string }
```

`GET /api/ci/failure` adds a line for each failing test on this list ("Known flaky in CI: …"). So does a `ci_failed` event's `failure`.

## Gaps in CI (`/api/ci/check`)

What [`gm ci check`](cli.md#gm-ci-check) finds in the project's checkout, shown on the **CI wait** page. `text` is what the command prints.

```ts
interface CiCheckView { check: {
    workflows: number; files: number; checked: number;   // source files, and those a job checks
    only_general?: { files: number; jobs: string[]; folders: [string, number][] };
    findings: { rule: string; file: string; line: number; about: string; text: string }[];   // line 0: not about one line
    allowed: [Finding, string][];      // with the exception's reason
    not_checked: string[]; notes: string[];
    error: string | null;              // nothing could be checked, and why
  }; text: string }
```

## Escapes (`/api/ci/escapes`)

`GET /api/ci/escapes?days=14` reads the push runs on the default branch over the last `days` (1 to 60), every one of them: it lists only that branch's push runs, in windows small enough for GitHub to list whole. Each suspect's runs are read from its branch. Every workflow that went from green to red is a break. For each break, newest first and 25 at most, it reads the failed jobs and their logs (three at most), the pull requests merged since the last green run, and each one's last run of the workflow and its jobs. Kept for 10 minutes.

```ts
interface CiEscapesView { escapes: {
    repo: string; base: string; since: string; days: number;
    push_runs: number; failed_push_runs: number;
    no_runner_runs: number;             // a job had no runner: neither failed nor green
    breaks: number;                     // green to red, per workflow
    escapes: {
      workflow: string; run: number; url: string; sha: string; at: string;
      jobs: string[]; tests: string[];  // tests marked when they broke the base more than once
      reason: string;                   // the suspect's, "several" or "direct_push"
      suspects: { number: number; title: string; author: string; url: string;
                  reason: "not_run" | "stale" | "job_not_run" | "merged_red" | "merge_skew" | "passed";
                  why: string; verified?: string }[];
      fixed?: string; fixed_after_s?: number }[];
    reasons: [string, number][];
    truncated: boolean;                 // fewer push runs read than GitHub counted
    runs_counted: number; runs_listed: number };
  text: string }
```

## The base moved (`/api/base-impact`)

`GET /api/base-impact?cwd=` traces what the default branch gained since the worktree at `cwd` branched off, and the worktree's own change (committed or not), through the code index to the test files each reaches. `impact` is null when the worktree is up to date or has no change of its own.

```ts
interface BaseImpactView {
  impact: { worktree: string; branch: string | null; base: string;
    commits: number; incoming: string[];   // what the base gained
    same_files: string[];                  // changed on both sides
    tests: string[];                       // test files both changes reach: run them again
    ours_tests: number; everything: string | null;   // why every test may be affected
    verified: [string, boolean] | null;    // a verified result's commit, and whether it holds
    verdict: "disjoint" | "tests" | "same-files" | "everything" } | null;
  text: string }
```

## Verified results (`/api/verify`, `/api/verified`)

`POST /api/verify` with `{cwd, base?, all?, job?, timeout?, publish?}` runs `gm verify --json` in the worktree at `cwd` as a child of the hub, and answers when it's done. Without `all` or `job`, it builds on the newest passing result on the branch (`--since auto`): test steps that passed there run only what changed since. The worktree must belong to a project the hub knows (under its path, or a git worktree of it) and have no uncommitted changes. Otherwise the answer is 404, or 409 with `uncommitted` listing up to 20 files. One verification runs per worktree at a time, and a result isn't kept if `HEAD` moved while it ran. Verifications of different worktrees queue for the machine: a quarter of the cores' worth run at once (at least one; `GITTEM_VERIFY_SLOTS` sets it), and `queued_s` in the answer says how long this one waited. `timeout` is seconds per step (default 900). `publish: true` also posts the commit status `gittem/verified` on GitHub. The answer is `{record, valid, signer, text, published, queued_s}`.

`GET /api/verified?cwd=&rev=HEAD` answers with the kept result for that commit, or 404. `valid` is false when the signature doesn't match the record or the record's tree isn't the commit's. `signer` is `this hub`, `teammate NAME (HUB)` for a paired hub's key, or `a key this hub doesn't know`.

```ts
interface VerifiedView {
  record: {
    v: 1; repo: string | null;            // owner/name
    commit: string; tree: string; base: string | null;
    changed: number; selection: string; workflows: string[];
    ok: boolean; started: string; secs: number;   // started: RFC 3339, UTC
    steps: { workflow: string; job: string; job_id?: string; matrix?: Record<string, string>;
             name: string; kind: string; command: string;
             ok: boolean; code: number | null; secs: number; timed_out: boolean;
             may_fail: boolean; failing_tests: string[];
             quarantined?: string[];      // failing tests quarantined on the default branch: the step passed
             log: string | null }[];             // relative to ~/.gittem/verified/ when kept there
    left_out?: { workflow: string; job: string; job_id?: string; matrix?: Record<string, string>;
                 name: string; kind: string; command?: string; why: string }[];
    not_run: Record<string, number>;      // steps left out, by why
    jobs_left_out: [string, string][];
    wrote: string[];                      // files the steps changed
    tools: Record<string, string>;        // toolchain versions
    since?: string;                       // the verified commit it built on
    carried?: string[];                   // "workflow · job · step" test steps carried over from it
    job?: string; all?: true;             // --job, --all
    machine: { hub: string; user: string; host: string; os: string; arch: string; gm: string };
    sig: string };                        // ed25519 by machine.hub over the record with sig ""
  valid: boolean; signer: string; text: string;
  published?: string | null }             // POST only: the status posted and the ref pushed
```

## Onboarding (`gm init`, `gm onboard`)

- `gm init [path] [--name] [--no-hub]`: a new project: `git init -b main`, `gittem.toml`
  (with an example check), `AGENTS.md`, `CLAUDE.md` (`@AGENTS.md`),
  `.gitignore`; then adds it to the hub (`GITTEM_HUB`, token from `GITTEM_TOKEN` or
  `~/.gittem/hub.token`). Existing files are never overwritten. A folder that already has code is
  onboarded instead; a folder that is already a gittem project just reports its status.
- `gm onboard [path] [--dry-run] [--json] [--no-hub]`: an existing repository: indexes it and
  reports git, the GitHub origin and sign-in, languages, test files and runners, CI/CD, agent rule
  files and gaps, checks (and how many prose rules could become checks), and the services map.
  Writes only `gittem.toml` (if missing) and adds the project to the hub.

## Design issues (`/api/design` → `apps[].issues`)

Per app, where components drift from the system, each with a recommendation: `duplicate` (same
component name in several files), `merge` (components whose code is mostly the same, grouped,
with % similarity), `family` (many shared components with the same role, e.g. 18 kinds of
Button), `bypass` (a general wrapper such as `AppCard` exists but files import the library's
`Card` directly), `hardcoded` (literal colors), `inline` (inline style objects), `unused`.
Computed with the design system once per index build. MCP: `design_system {issues: true}`, or
`design_system {component}` includes the issues that component is part of.

## Services (`/api/services`)

Shown on the **Services** page (`/services`).

`GET /api/services?project=` returns the system map: every deployable unit in the project and how the
units connect. It is built once per index (about 1.5 s on a 22k-file monorepo, prebuilt after each
reindex) and then served from memory.

Units are found from what ships or runs:

| Source | Unit |
| --- | --- |
| `Dockerfile` (+ `Dockerrun.aws.json`) | `service`, or `job` under `jobs/`, `workers/`, `cron/` |
| compose `services:` | built services map to their folder's unit; image-only ones become `database`, `cache`, `queue` or `container` |
| `package.json` with next/vite/expo/electron/express… | `web-app`, `mobile-app`, `desktop-app`, `service` |
| `.csproj` (`Sdk.Web`, MAUI + `Exe`, `Exe`) | `service`, `mobile-app`, `tool` |
| `def handler(event, context)`, `export const handler`, `ILambdaContext`, `lambda.Start` | `lambda`, with its trigger (a schedule from `<name>_config.*`, or records / events / http from the handler) |

Links:

- `api`: the unit's code, or a library it imports (up to 3 hops), consumes a GraphQL field or HTTP
  route another unit provides (see contracts in `gm index --contracts`). `via` lists the contracts
  and the library files the calls go through.
- `depends_on` and `env`: compose `depends_on`, and other services named in a service's environment URLs.

```ts
interface ServiceUnit { id: string; name: string; kind: UnitKind; runtime: string | null; root: string; entry: string;
  deploy: string[]; trigger: string | null; group: string | null; files: number; provides: number }
interface ServiceLink { from: string; to: string; kind: "api" | "depends_on" | "env"; count: number; via: string[] }
```

CLI: `gm index <repo> --services`. MCP: `services {unit?, project?}`: one unit's callers and callees, or
all units with lambdas summarized per folder.

## Design system (`/api/design`)

Shown on the **Design system** page (`/design`).

Detected from the code; `[design]` in `gittem.toml` names folders the defaults miss ([project settings](cli.md#project-settings)). Per UI app (a `package.json` with React, Vue, Svelte or Solid):

- **Libraries**: shadcn/ui (`components.json`), MUI, Chakra UI, Mantine, Ant Design, Radix, Base UI, Headless UI, React Aria, Tailwind CSS, Emotion, styled-components.
- **Tokens**: CSS custom properties in `:root`, `.dark` and `@theme` blocks (light and dark values), W3C `*.tokens.json` files, and literal colors, radii, fonts, spacing and shadows in a theme kept in code (`theme_file`, such as an MUI `createTheme` module, plus the other modules of its `theme/` folder), named by their path (`palette.primary.main`). Component style overrides aren't tokens. `tokens_note` says "unsupported design system" when the app's library keeps its theme in code and none of it could be read.
- **Components**: exported PascalCase components. `primitive` = in the UI kit folder (`design.primitives`, the shadcn `ui` alias, `components/ui`, or `components/core`); `composite` = other shared components under `components/`, ranked by `used_by` (how many files import them). `variants` come from `cva(...)` definitions; Storybook stories are linked by file name.
- **Guidance**: `DESIGN.md`, `STYLEGUIDE.md` and friends in the repo or the app. A generated guide says to read the team's own guide first.

**Live previews** render the real components with the app's own Vite: gittem writes a small gallery into `<app>/node_modules/.gittem/preview` (never into tracked files), merges the app's `vite.config.*` (aliases, plugins, Tailwind via `@source`), imports its global CSS and serves it on `127.0.0.1`. Every `cva` variant is shown side by side; the usual primitives (menus, selects, dialogs, tabs, tooltips, sheets, cards, tables, …) render as small interactive compositions. `?only=Button,Card` and `?theme=dark` select; the GUI syncs the theme by `postMessage`. Previews need a Vite app with its dependencies installed (`preview_blocker` says why not otherwise); Next.js apps: use Storybook for now.

CLI: `gm design [--json]`, `gm design --write` (DESIGN.md + suggested checks: no literal colors outside the UI kit and theme, `Button` instead of raw `<button>`), `gm design --preview web [--port 7430]`. MCP: `design_system { app?, component? }`.

## Agent rules and MCP configs (`/api/rules`, `/api/mcp`)

Shown on the **Agent context** page (`/context`): Rules, Files, Coverage, Findings and MCP servers tabs.

`GET /api/rules` scans the project for every agent's instruction files: `CLAUDE.md` / `CLAUDE.local.md` / `AGENTS.md` / `GEMINI.md` in any directory (nested ones are scoped to their dir), `.cursorrules`, `.cursor/rules/**/*.mdc|md`, `.github/copilot-instructions.md`, `.github/instructions/*.instructions.md`, `.windsurfrules`, `.windsurf/rules/*`, `.clinerules` (file or dir), `.continue/rules/*`, `.junie/guidelines.md`, `.roo/rules*/`, `.roorules`, `CONVENTIONS.md`, `.claude/CLAUDE.md`, `.claude/rules/**/*.md`, `.claude/commands/*`, `.claude/skills/*/SKILL.md`. It respects `.gitignore` and the index's skip dirs, but still finds gitignored `CLAUDE.local.md`.

```ts
interface RulesReport {
  project: string; root: string; scanned_at: number; duration_ms: number;
  files: { path; kind; kind_label; agents: AgentId[]; scope; size; lines; headings; rules: { text, norm, line, section }[];
           symlink_to; is_pointer; on_demand; personal; applies_to; path_scoped: boolean; always_apply; description; content }[];
  agents: { id: AgentId; name; reads; files: string[]; rules: number; missing: number; has_instructions: boolean; note }[];
  findings: Finding[];   // kind: missing | drift | conflict | duplicate | pointer | uncovered
  pointers: { from; to; kind: "symlink" | "import" | "reference" }[];
  unified: { text; norm; scope; sources: { path, line, text }[]; agents: AgentId[]; missing_for: AgentId[]; enforced_by: string[] }[];
  checks: { found: boolean; path: "gittem.toml"; defs: CheckDef[]; errors: number; enforced_rules: number };
  suggested_checks: { rule; scope; sources: RuleRef[]; id; kind: CheckKind; confidence: "high" | "medium"; toml: string; explain: string }[];
}
interface Finding { kind; severity: "warning" | "info"; scope; title; detail; present_in: string[]; missing_for: AgentId[]; missing_files: string[]; rules: { path, line, text }[] }
type AgentId = "claude" | "codex" | "cursor" | "copilot" | "gemini" | "windsurf" | "cline" | "continue" | "junie" | "roo" | "aider" | "opencode";
```

Rules are bullet/numbered lines and short imperative lines, outside code fences. They are compared after normalizing case, punctuation, markdown and contractions; near-duplicates (word overlap) count as the same rule worded differently (`drift`), and near-duplicates where one side is negated are a `conflict`. `@path` imports, symlinks and short "see AGENTS.md" stubs are followed.

`GET /api/mcp` reads `.mcp.json` (Claude Code), `.cursor/mcp.json`, `.vscode/mcp.json` (Copilot), `.gemini/settings.json`, `opencode.json[c]`, `.codex/config.toml` and `.roo/mcp.json`:

```ts
interface McpReport {
  project; root; scanned_at;
  files: { path; agents: AgentId[]; servers: number; error: string | null }[];
  agents_with_config: AgentId[];
  servers: { name; agent; file; transport: "stdio" | "http" | "sse"; command: string | null; url: string | null;
             env_keys: string[]; header_keys: string[]; disabled: boolean }[];
  matrix: { name; agents: AgentId[]; missing_for: AgentId[]; variants: number }[];
  findings: Finding[];
}
```

`/api/mcp-keys` has the keys for agents that read code [over HTTP](mcp.md#over-http). A request from an agent may only read them.

| Route | |
|---|---|
| `GET /api/mcp-keys` | `{ address, keys: { id, name, projects: string[] \| null, created_at, used_at: number \| null }[] }`. `projects: null` is every project; `used_at` is since the hub started. |
| `POST /api/mcp-keys` | `{ name, projects: string[] }` or `{ name, all_projects: true }` → `{ id, name, key, address }`. The only answer that has the key. |
| `DELETE /api/mcp-keys/{id}` | Revoke one, by id or name |

The `mcp_keys` event on `/api/events` says the list changed.

`command` has secret-looking arguments replaced with `‹redacted›`; `url` drops credentials and query values.

Each rule in `files[].rules` and each entry in `unified` has `enforced_by`: the ids of the checks that enforce it. A check enforces a rule when its `source` (`AGENTS.md:12`) names the rule's file and line, or when its `description` says the same thing. `suggested_checks` holds draft checks, as YAML ready to paste, for the prose rules that aren't enforced yet but could be checked by machine.

## Enforced rules

The file format and the rule kinds are documented in [checks.md](checks.md). The same engine runs in `gm check`, `GET /api/checks` and the MCP tool `check_changes`.

```ts
type CheckKind = "forbid_pattern" | "require_pattern" | "forbid_import" | "require_file" | "forbid_file" | "max_lines" | "immutable" | "command" | "commit_message" | "change_together" | "code";
interface CheckDef { id; description; kind: CheckKind; severity: "error" | "warn"; paths: string[]; except: string[];
                     source: string | null; enabled: boolean; line: number | null /* in the YAML */; params: object }
interface CheckReport {
  project; root; config_path: "gittem.toml"; config_found: boolean;
  mode: "tree" | "change";            // "change" falls back to "tree" outside git or with an unknown base (see base_note)
  git: boolean; base: string | null; base_sha: string | null /* merge-base */; base_note: string | null;
  changed_files: string[] | null;     // change mode only
  files_scanned; checked_at; duration_ms;
  parse_errors: { line: number | null; column: number | null; check: string | null; message }[];
  checks: (CheckDef & { status: "pass" | "fail" | "open" | "skipped" | "disabled" | "planned"; note: string | null;
           files_checked; violation_count; violations: { path; line: number | null; excerpt: string | null; message }[] /* max 200 */;
           known?: number;             // recorded in .gittem/known/<id>.txt and still there
           idle?: string[];            // parts of the rule that do nothing
           duration_us })[];
  notes?: string[];                   // about the setup, not one check
  summary: { checks; passed; failed; errors; warnings; skipped; violations };
  ok: boolean | null;                 // no parse errors and no failing `error` check; null without a checks file
}
```

`open` is a rule that needs the pull request's description, with what it asks for in `note`. `command` checks are listed with the status `planned`. The hub never runs a command on request.

## Attention (`/api/attention`)

Shown on **Home** (`/`) and as the sidebar's counts. One call returns a count per feature, each read from that feature's own cache, so the call is cheap (p95 0.3 ms warm). A part that isn't ready within 400 ms is `null`, is named in `pending`, and keeps computing in the background; the GUI asks again every 4 s for a minute while something is pending, then once a minute. A part that is `null` and not in `pending` has nothing to show, like pull requests for a repository that isn't on GitHub.

```ts
{
  project: string
  conflicts: { high, low, rebase, hotspots, work, computed_at } | null
  worktrees: { total, active, dirty, merged }
  watches: { active, events_24h, last: WatchEvent | null }
  pulls: { open, failing, changes_requested, approved, runs_failed, runs_running, issues } | null  // null: no GitHub repo
  context: { score, stale, inconsistent, tokens, violations, day } | null  // last daily snapshot
  deps: { vulnerable, license_errors, license_warnings, deprecated, outdated, total, public, advisories_unchecked, registry_unchecked, lookup } | null  // last inventory, however old
  dead_code: { symbols, files, lines } | null
  comments: { todo, commented_out, suppressions, stale_refs } | null
  effects: { open, leftovers }  // open side-effect entries; leftovers: still running or holding something
  pending: string[]  // the parts above still being computed
}
```

`conflicts.breaks` counts work that removes what other work starts using.

`GET /api/conflicts?summary=true` gives `{ project, computed_at, work: [{ id, kind, pr, branch, high, low, rebase, breaks, twins, migrations }] }`, only for work with some risk. Worktree and Pull request rows use it for their conflict badges.

## Conflicts before they happen (`/api/conflicts`)

Shown on the **Conflicts** page (`/conflicts`).

The daemon compares every piece of in-flight work with the branch it merges into:

- each worktree, uncommitted edits and untracked files included;
- each open pull request whose branch is fetched.

A worktree whose PR is already merged or closed, with no new uncommitted changes, is finished and left out.

The target is the PR's base. For a worktree, it's the long-lived branch it started from most recently (`origin/develop`, `origin/main`, …). Everything runs read-only: `git merge-base` and `git diff -U0`, with optional locks and fsmonitor off.

How it compares:

- Hunks are moved into the target's current line numbers, using the target's own changes since the merge base. Two branches started at different points therefore compare like with like.
- Two changes conflict when they overlap or touch. The same edit on both sides, as with a cherry-pick or a stacked PR, doesn't count.
- Work aimed at different targets is never paired.

What it reports:

- `work[]`: each piece of work with its `target` and `base_conflicts`, the files where the target already changed the same lines (rebase now).
- `overlaps[]`: pairs of work, as `risk: high` (same lines, both add a file differently, or both change a file git can't merge: `whole`) or `low` (different parts of a file). A file where one side already conflicts with its target is marked `rebase`.
- `hotspots[]`: files three or more pieces of work change. Each comes with advice for its kind: lockfile, changelog, generated, registry, migration or plain file.
- `in_flight`: path → work, used for "who else is editing this file".
- `breaks[]`: `{ removes, user, name, defined_in, used_at }`: work (`removes`) that stops defining a name other work (`user`) starts using at `used_at`. Only names of four letters or more the project defines once. A watch's `conflict` event fires for each new one.
- `twins[]`: `{ a, b, name, a_at, b_at }`: two pieces of work aimed at the same branch that each add a definition of one new name in the same folder, at `a_at` and `b_at` (`path:line`). Only names of four letters or more the project doesn't define, and not conventional ones (`init`, `setUp`, `constructor`, …). Whichever merges second defines it twice, or keeps a second copy of one helper. A watch's `conflict` event fires for each new one.
- `regenerated[]`: `{ path, generator, work }`: generated files several pieces of work change, where [`gm generate --merges on`](cli.md#gm-generate) resolves their conflicts. They are left out of `overlaps`, `hotspots` and `base_conflicts`.
- `migrations[]`: `{ a, b, target, for_a, for_b }`: a [database migration in the place of another](../guide/in-flight.md#parallel-migrations). `b` and `for_b` are null when the other one is in `target` already. `for_a` and `for_b` are the pair as each side sees it: `{ tool, kind, parent, mine, theirs, fix }`, where `kind` is `parent` (both come after `parent`), `number` (both have that number) or `late` (the other's is later), `mine` and `theirs` are paths, and `fix` is what to change once the other is in. A watch's `conflict` event fires for each new one.

Query parameters:

- `?paths=a,b` answers who is changing those paths.
- `?here=<cwd>` adds `you`: the asker's own work and its overlaps.

Each pass is cached per work item and per target diff, and rerun only when a worktree, PR or target moves. The `conflicts` SSE event carries the summary.

Measured on a large production monorepo, with 117 pieces of work (33 worktrees, 84 PRs):

- **Speed:** a cold pass takes 12 s in the background.
- **Quality:** scored against real merges (`git merge-tree` in a throwaway mirror clone: merge A into the target, then B on top) on 69 PR pairs. Pairs: 85% precision, 100% recall. Files: 82% precision, 100% recall.

## Watches: wake an agent when something happens (`/api/watches`)

Shown on the **Watches** page (`/watches`).

A watch names a target (`pr`, `branch` or `worktree`; none means the whole project) and the events it wants.

Event kinds:

- `merged`, `closed`, `reopened`
- `ci_failed`, `ci_passed`. A `ci_failed` event carries `failure`, why the run failed (see `GET /api/ci/failure`), or why that couldn't be read, when GitHub answered within 30 s. If no runner picked up a job, the title says "had no runner" and `failure` says to run it again.
- `approved`, `changes_requested`
- `conflict`: a new high-risk overlap or rebase conflict for that work
- `base_moved`: the default branch moved. A watch on a worktree with a change of its own gets that worktree's assessment instead: title and detail say whether the move reaches the change's tests, which test files to run again, and files changed on both sides. `involves` holds the worktree and branch. The move itself goes to the other watches; its `involves` lists the worktrees and branches that were assessed, as `assessed:<path>`.
- `job_failed`, `job_succeeded`
- `message`, `board`: a teammate wrote to you or that branch; a board task was added, or one you hold was claimed or updated
- `diagnostics`: the hub's check after an edit found more type or lint errors in a worktree than before. `involves` holds the worktree
- `ready`, `not_ready`: the pull request is [ready to merge](cli.md#ready-to-merge) as the repository defines it, or something needs its author first (the detail lists what, and the review threads). Each goes only to the watch that asked, `ready` once per commit and `not_ready` once for each new set of blockers.

Where events come from:

- **GitHub:** transitions between snapshots of the PR and run data. Watched projects poll every 30 s. A watched PR that isn't open is looked up by number, so watching an already-merged PR fires at once.
- **Local:** the conflict report and the job system.

Ways to be woken:

- **Long-poll:** `GET /api/watch/events?watch=<id>&since=<seq>&wait=<s>` (≤ 600 s).
- **Wake command:** the watch's `wake` runs as a job. The event is passed in `$GITTEM_EVENT_KIND`, `$GITTEM_PR`, `$GITTEM_EVENT_SEQ` and `$GITTEM_EVENT_B64` (base64 JSON), never pasted into the command. Wake jobs don't trigger watches themselves.
- **SSE:** `watch_event`.

Endpoints:

- `POST /api/watches` `{pr?, branch?, worktree?, events?, wake?, resume?, node?, once?, hours?, label?}`. `resume: true` (with `worktree`, not with `wake`) fills `wake` with a command that resumes the Claude Code session the context hooks last saw in that worktree, and defaults `events` to `ci_failed`, `changes_requested`, `conflict`. It's 409 when no session was seen there.
- `GET /api/watches` lists watches and recent events.
- `DELETE /api/watches/{id}`

Watches are kept in `hub-watches.json` and expire after `hours` (default 24, max 168).

`gm wait --pr 123 --until merged,ci` blocks until the event, prints it and exits:

- 0 on the event
- 2 if it was a failure (CI failed, changes requested, a conflict)
- 124 on `--timeout`

It survives hub restarts, and what happened while the hub was down fires once it is back. Run it as a background command and the agent is resumed when it exits. Measured: a job failure woke `gm wait` in 0.21 s, and watching an already-merged monorepo PR fired at once.

## Inbox (`/api/inbox`)

What needs the person, over all projects ([the inbox](../guide/inbox.md), [`gm inbox`](cli.md#gm-inbox)). The `inbox` event says it changed.

| Method | Path | |
|---|---|---|
| GET | `/api/inbox?state=&project=` | `{ items, counts: { open, unread, urgent, snoozed } }`, most urgent first. `state` is `open` (the default), `snoozed`, `done` or `all`; `project` leaves out other projects' items |
| GET | `/api/inbox?cwd=&state=` | `{ project, branch, items }`: only the items about the branch checked out at `cwd` |
| POST | `/api/inbox` | Body `{ ids, action, until? }`, where `action` is `read`, `done`, `snooze` (until `until`, ms, at most 30 days ahead) or `reopen` → `{ items, counts }`. `404` for an unknown id, and nothing is changed then; `400` for marking a waiting approval done or snoozing it |

A request with an `x-gittem-agent` header has to give `cwd`, and gets `403` for `POST`.

An item: `{ id, kind, priority, state, project, title, detail, link, url, branches, at, changed_at, read, snoozed_until, done_at, closed_at }`.

- `id` stays the same for the same thing.
- `kind`: `secret_approval`, `service_died`, `disk`, `ci_failed`, `review`, `conflict`, `ready_to_merge`, `node_offline`, `message`, `left_behind`, `credential` or `feedback`.
- `priority`: `urgent`, `normal` or `low`.
- `link`: the GUI page that handles it. `url`: where it is on GitHub, or null.
- `changed_at`: when it last had news. `closed_at`: when its cause was gone.

Kept in `hub-inbox.json`: at most 500 open items, and 200 closed ones for a week.

## Feedback (`/api/feedback`)

What agents and people report about gittem ([guide](../guide/feedback.md), [`gm feedback`](cli.md#gm-feedback)). The `feedback` event says it changed.

| Method | Path | |
|---|---|---|
| POST | `/api/feedback` | Body `{ kind, text, about?, cwd?, session?, version?, calls?: { at, tool, on?, failed? }[] }` → `{ id, count, about, muted, answer }`. `kind` is `bug`, `request`, `irrelevant`, `wrong` or `helpful`; `calls` are the caller's last tool calls, oldest first. `muted` is `always` or `same` (while it says the same) when the item stays away from the session. `400` for an empty text or past the [limits](../guide/feedback.md#limits) |
| GET | `/api/feedback?state=&project=&cwd=` | `{ note, reports, elsewhere, counts: { since, projects } }`, newest first. `state` is `open` (the default), `done` or `all`; `project`, or the project holding `cwd`, leaves out what was said in others, and `elsewhere` counts it |
| POST | `/api/feedback/done` | Body `{ ids, done }` → `{ note, reports }`. `404` for an unknown id, and nothing is changed then |
| GET | `/api/feedback/:id/issue` | `{ repo, title, body, url }`: the report as a GitHub issue, and GitHub's page for a new issue filled in with it. Nothing is sent. `403` with an `x-gittem-agent` header |

A report: `{ id, kind, first_at, last_at, count, done_at, done_by, projects, said }`. `said` has the last four times it was made: `{ at, text, agent, session, project, branch, version, about: { what, sort, tool } | null, before: { at, what, why, tool }[] }`. `text` is an agent's words: show it as plain text.

`counts.projects` maps a project to its kinds of context: `{ kind, tool, label, setting, given, tokens, irrelevant, wrong, helpful }`. `given` and `tokens` are null for a tool.

Kept in `hub-feedback.json`, at most 300 reports.

## Similar (`/api/similar`)

`POST /api/similar`: issues and pull requests like a text, and who is on an issue already ([guide](../guide/in-flight.md#the-same-work-twice)). `400` without a title, a body or a number.

Body: `{ title?, body?, number?, limit?, before?, project?, cwd?, wait? }`. `number` asks about an issue or a pull request, with the text left out or as it was filed. `before` counts only those with a lower number. `cwd` picks the project, and says which checkout is the asker's own. `wait` is how many seconds to wait for the repository to be read (default 60).

```ts
{
  project: string; number: number | null;
  title: string | null; state: string | null;   // of `number`, when it was read
  on_it: { kind: "pull_request" | "session" | "worktree" | "task" | "teammate" | "assignee"; text: string; url?: string; path?: string }[];
  similar: {
    kind: "issue" | "pull_request"; number: number; title: string; url: string; author: string;
    state: string;                // open, draft, closed, merged
    updated_at: number;
    duplicate_of?: number;        // the original closed too long ago to be listed
    via?: { kind; number; title; state }[];  // its duplicates and pull requests that match
    shares: string[];             // the rarest words both have
    strong: boolean;              // what agents are told unasked
  }[];
  read: { issues: number; pull_requests: number; at: number | null; reading: boolean; error: string | null };
}
```

## Side effects (`/api/effects`)

What agents did outside their repositories ([`gm effects`](cli.md#gm-effects)).

| Method | Path | |
|---|---|---|
| GET | `/api/effects?project=&session=&all=&limit=` | Open entries (with `all`, closed ones too), newest first, with the hub's watches and jobs agents started that are still there: `effects` (`id`, `kind`, `what`, `undo`, `url`, `here`, `session`, `agent`, `project`, `cwd`, `at`, `open`, `leftover` (usually only for a session, so it should probably go), `unsure` (what it's on couldn't be asked whether it's still there), `closed_at`, `closed_by`), `total` and `text` |
| POST | `/api/effects/{id}/done` | Mark one handled; a watch (`w-…`) is removed and a job (`job-…`) cancelled |

A process left in the background also has its `pid` and `started`, and is closed (`exited`) once that process has ended. Its undo is `kill <pid>`; when others run the same command line and the hook can't tell which is the session's, there is no undo and `what` says so.

Entries come from the hooks: `POST /api/context` with moment `did` (after a shell command that may have changed something) or `tested`, and `effects`, read from the command and its output by `gm context hook`.

## Dead code (`/api/deadcode`)

Functions, classes and methods with no reference anywhere: other files, more uses in their own file, configs, templates, project files. Also source files nothing imports that aren't entry points. Each symbol has a confidence:

- `high`: private, or nothing could reach it by name.
- `medium`: public, so it could still be used by name from outside.

Skipped as false positives:

- tests, decorated or attributed definitions, framework conventions (Next.js `app/` and `pages/` exports, `override`)
- generated code (`swagger`, `openapi`, `codegen`, `generated`)
- C# MVVM `On…Changed` hooks, `partial` members, and XAML markup extensions, converters and behaviors

Monorepo results:

- 462 symbols (9.9k lines) and 55 files (3.8k lines), from 257k symbols checked in 1.7 s, computed after each reindex.
- A `git grep` spot check of 14 sampled medium-confidence symbols found 13 referenced only in their own file.

Shown on the **Dead code** page (`/dead-code`), and to agents through the MCP tool `dead_code`.

## Context quality (`/api/context-quality`)

How big, how effective and how current the agents' instructions are. The score is 0–100, the weighted average of these parts (weight in brackets):

- **Size** (20): tokens of standing context for the agent that loads the most. Lean is under 3k tokens; 25k is the ceiling.
- **Freshness** (20): the stale and out-of-step findings.
- **Enforced** (15): rules backed by a check.
- **Followed** (15): violations of enforced checks in the code now.
- **Actionable** (10): vague rules like "write clean code".
- **No repeats** (10): bytes of the same rule copied across files.
- **Coverage** (10): rules some agents miss.

The response also has:

- per-agent sizes: every session, scoped folders, on demand;
- the repeated and vague rules;
- daily snapshots in `hub-context-history.json`, recorded by the daemon even when nobody opens the page;
- the size over time, rebuilt from first-parent git history: one `git log --raw` replayed over the instruction files plus one `cat-file` batch, computed in the background and cached per HEAD.

Monorepo:

- Score 58.
- Claude loads 10.1k tokens (39.5 KB) every session, and 566 KB of skills are on demand.
- 0 of 666 rules are enforced, and 22 are stale.
- Instruction files grew from 1.8 KB (Sep 2025) to 829 KB in 71 files today.
- The history takes 22 s in the background; the endpoint answers in about 0.1 s.

Shown on the **Agent context** page (`/context`), Quality tab.

## Team (`/api/team`, `/team/*`)

Paired hubs ([guide](../guide/team.md)).

**Local routes** (this hub's token):

| Route | Does |
|---|---|
| `GET /api/team` | You; teammates with their presence (in-flight work) and status; settings; cache stats. `?version=&wait=` long-polls for a change |
| `POST /api/team/invite` | `{invite, expires_at, url}`; 409 without a team address |
| `POST /api/team/join` `{invite}` | Pair and get introduced |
| `PATCH /api/team/peers/:id` `{trust_builds}` · `DELETE /api/team/peers/:id` | Trust for builds; remove |
| `POST /api/team/settings` `{share_paths, private_repos}` | What is shared |
| `POST /api/team/events` | Write an event: `{kind: msg, task, claim, update, lease or release; to?, re?, title?, text, status?, paths?, minutes?, agent?, branch?, project?}` |
| `GET /api/team/messages?reader=&since=&limit=` | Messages for `reader` (`me` or `branch:<b>`), `unread`, `next` (for `/read`) |
| `POST /api/team/read` `{reader, upto}` | Mark read |
| `GET /api/team/board` | Tasks (folded: holder, lost claims, notes) and active leases |
| `GET /api/team/who?paths=a,b` | Per path: teammates changing it, leases on it |

**Peer routes** are served on `--team-listen` only.
- Every request carries `x-gittem-id` (the hub's public key), `x-gittem-ts` and `x-gittem-sig`.
- The signature is ed25519 over `METHOD`, `path?query`, `ts` and `blake3(body)`, joined with newlines.
- The timestamp must be within 5 minutes.

| Route | Who | Does |
|---|---|---|
| `POST /team/pair` | anyone with an invite code | Redeem it. The answer is signed by the inviter and holds an introduction to show the rest of the team |
| `POST /team/hello` | a hub introduced by a teammate | Join with the introduction |
| `GET /team/feed?since=` | teammates | Presence, plus this hub's own events after `since` |
| `POST /team/nudge` | teammates | "I wrote something": pull now |
| `GET /team/parse/:repo` | teammates | The repo's parse pack |
| `GET /team/cas/:hash` · `GET /team/ac/:key` | teammates | Cache blobs and signed entries |

SSE: a `team` event whenever peers, presence, events or read state change.

## Shared cache (`/api/cache`)

| Route | Does |
|---|---|
| `GET /api/cache/cas/:blake3` | A blob, from here or a teammate (checked by hash). `HEAD` answers from here only. `PUT` stores one (the hash must match) |
| `PUT /api/cache/blob` | Store a blob; returns `{digest, size}` |
| `GET /api/cache/ac/:key` | An entry `{key, outputs: [{path, digest, size, exec}], meta, signer, sig}`, with its blobs fetched, from here or a teammate trusted for builds. Adds `signer_user` and `mine` |
| `PUT /api/cache/ac/:key` | Store an entry; this hub signs it. Its blobs must already be here |
| `GET`, `HEAD`, `PUT /api/cache/kv/*key` | Plain key/value for ccache, sccache (WebDAV), and Bazel and Gradle HTTP caches |
| `GET /api/cache/stats` | Hits (local, from teammates, per teammate), misses, refused, bytes, parse packs received |
| `GET /api/cache/builds?project=&path=` | The [compile and package caches](../guide/build-caches.md) of a checkout's tools: `{caches: [{tool, title, keeps, state, managed, why, fix?, dir?, bytes?, limit?, counts?: {hits, misses, saved_ms?}}], config_error, config_file, text}`. `state`: `on` (shared between worktrees), `per-worktree`, `off` or `not-installed`. `managed`: gittem turns it on and off |
| `POST /api/cache/builds?project=` | `{tool: "sccache" \| "ccache", on, size?}`: turn one on or off for this user → `{text}`. 409 when it isn't installed or the size is wrong |

The body limit on cache routes is 2 GiB.

## Toolchain, diagnostics and coverage

| Route | |
|---|---|
| `GET /api/tools?project=` | The resolved toolchain ([`gm tools`](cli.md#gm-tools)): per language and job, the tool, where it came from (`configured`, `detected`, `default`), the folders it runs in, its executable, and the install command when it's missing. |
| `GET /api/failures?path=&project=` | The checkout's last failing test run and each failure's label (`gm failures`): `{ run: { at, cmd, source, failed, passed } \| null, report: { failures: { test, label, why, url }[], … } \| null }`. `run` is null when no failing run is recorded on this code. |
| `GET /api/diagnostics?path=&project=&wait=` | Problems the checkout's change introduced ([`gm diag`](cli.md#gm-diag)). `path` is any folder in the checkout. `wait` (seconds) waits for a check in progress. With no arguments: the last report of every watched worktree. |
| `GET /api/code/precise-references?path=&file=&line=&name=&wait=` | Exact references from the language's own server, for the symbol `name` on `line` of `file`. `status` is `ok`, `loading` (the server is still loading the project; retry), or `unsupported`. `wait` defaults to 20 s. |
| `GET /api/coverage?path=&project=` | The coverage history and the latest run: `{tracking, running, tools, points:[{commit, branch, dirty, scope, at, lines, covered, pct, files, tools}], latest:{commit, scope, at, ms, lines, covered, runs, files:[{path, lines, covered}]}}`. `tracking` is true when `coverage = "track"` is set. `running` is true while a full run is going. `latest` is the newest full run (else the newest run), with files sorted by untested lines. |
| `POST /api/coverage/run?project=` | Runs the whole suite under coverage in the background. When it finishes, the result goes into the history and a `coverage` event is sent. `started` is false if a run is already going. |
| `GET /api/coverage/patch?path=&wait=` | Runs the tests the checkout's change affects under coverage, and returns `{running, tests, ms, runs, patch:{base, lines, covered, uncovered:[[file, [[from, to]]]], not_measured, files}}`. One run at a time per checkout; a run with no edits since is reused. `wait` defaults to 50 s. |

The hub rechecks a worktree 400 ms after its source or config files change, with checkers kept running between edits: at most 6 at a time, stopped after 5 minutes without edits. Where a `tsconfig.json` only refers to other configs, each of those is checked. Checkers and language servers together may hold an eighth of the machine's memory (between 1 and 8 GB; `GITTEM_HELPERS_MEMORY_MB` sets it). The hub remembers what each project's took, and before it starts one, it stops those unused the longest to make room. The first check of a project it doesn't know yet runs alone, to be measured. When there is no room, a check in the background waits its turn, up to 5 minutes; one an agent or a person asks for starts at once. A checker that needs more than all of it runs once per check instead. When less than a sixth of the memory is free, they stop, and a worktree is only checked when an agent or a person asks: `error` says so. When the error count goes up, it fires the watch event `diagnostics`. Turn this off with `GITTEM_DIAGNOSTICS=off` or `diagnostics = "off"` in `gittem.toml`.

## Secrets (`/api/secrets`)

| Route | |
|---|---|
| `GET /api/secrets?project=` | Without a policy in the checkout, or with one gm can't read: `{configured: false, policy_error, agent_policy, agent_policy_error, keystore, stored:[stage]}`, where `stored` is what another checkout of the same repository synced. Otherwise, names only, never values: `{configured, policy, policy_warnings, missing_apps, agent_policy, agent_policy_error, differs, source, default_stage, stages:[{stage, synced_at, names:[{name, kind, from, agents, proxy, database, approval}], failed, agents}], agents:{stages, deny, commands, proxy:[{name, hosts, url}], databases:[{url} \| {password, host, port, user}], approve:[{name, every}]}, apps, keystore, audit:[{at, who, action, stage, detail, names, allowed}]}`. A name's `proxy` lists the hosts gm sends its value to when agents get a placeholder, and `database` is true for the password of a database gm logs in to for them. `approval` is `session` or `run` when a person has to approve it first, else null. The three are empty for a plain value from the policy, which agents get as it is. `policy` is where the checkout's own policy stands (`{"Reviewed": "<ref>"}`, `"Trusted"` or `"Working"`), `policy_warnings` what is wrong with it, and `missing_apps` the apps in it whose folder isn't there. `agent_policy` is the one agents work under, or null with the reason in `agent_policy_error`. What the answer says about agents (`agents`, and a name's `agents`, `proxy`, `database` and `approval`) follows that one; the top-level `agents` is null without it. `differs` lists the sections in which the checkout's own says something else. |
| `POST /api/secrets/sync?project=&stage=` | Sync a stage from the source now, with the hub's AWS credentials. Returns `[{stage, synced, failed, error, kept, ms}]`: the names that couldn't be read, the source's first error, and which of them still have the value of an earlier sync (name to time read). Or an error saying how to sign in. |
| `GET /api/secrets/approvals` | Over all projects, what agents asked for with `gm run --ask` and nobody has answered, and the approvals in force: `[{id, project, at, who, stage, names, every, command, folder, tool, waiting}]`. `tool`: `names` has an extension's tool instead of a secret, and `command` the call to it. The `approvals` event on `/api/events` says the list changed. |
| `POST /api/secrets/approvals/{id}` | Body `{project, approve}`. Answer a request, or end an approval in force with `approve: false`. `403` for a request with an `x-gittem-agent` header, `409` when it was answered or is too old. |

## Extensions (`/api/extensions`)

A repository's [extensions](../guide/extensions.md). `GET` and trust take `project=` or `path=<a folder in the checkout>`. The `extensions` event on `/api/events` says trust, a process or the log changed.

| Route | |
|---|---|
| `GET /api/extensions` | `{extensions, note}`. Each: `{id, state, version, description, hash, in_checkout, problems, warnings, command, build, files, permissions:[{kind, asks, enforced, note}], hooks, approval, changes, trusted_at, runs, process, tools}`. `state` is `trusted`, `changed`, `new` or `invalid`, for the checkout's version. `runs` is the version that runs, `{version, hash, from}` with `from` `checkout` or `merged`, or `null`. `process`: `{state}`, one of `stopped`, `starting`, `running` (with `pid`, `seconds`) or `crashed` (with `error`, `crashes`). `tools`: `[{name, description, approval}]`, `null` until it has started once. `note` says what isn't enforced. |
| `GET /api/extensions/log?extension=&last=` | The calls, newest first: `[{at, who, extension, version, action, args, outcome, ms}]`. `args` has names, never values. `last` is 100 by default, at most 1,000. |
| `POST /api/extensions/{id}/trust` | Body `{hash}`: trust the version with this hash, and start it once to read its tools. `403` for a request with an `x-gittem-agent` header, `409` when the version is another one by now. |
| `DELETE /api/extensions/{id}/trust` | No version of it runs any more. `403` for an agent. |
| `POST /api/extensions/{id}/call` | Body `{path, tool, args}` → `{result}`, the tool's MCP result, or `{served: false}` when no project of this hub holds `path`. With an `x-gittem-agent` header, a tool in `agent.approval` waits for a person. `502 {error}` when it isn't trusted, is refused, times out or crashes. |

## Local services (`/api/local-services`)

All take `path=<a folder in the checkout>` or `project=`. Start, stop and restart take the `x-gittem-agent` header like `POST /api/jobs`.

| Route | |
|---|---|
| `GET /api/local-services` | `{checkout, file, configured, error, services:[{name, def, status}], elsewhere:[status]}`. `def` is the entry from `gittem.toml`; `status` is `{name, checkout, state, pid, started_at, ready_at, ended_at, exit_code, agent, stage, port, log_lines, restarts?}`, where `state` is `stopped`, `starting`, `running`, `ready`, `stopping`, `restarting` (waiting to start again after a crash), `exited` or `failed`. `restarts`: times it was started again in the current run of crashes. `elsewhere`: services that run, or failed, in the project's other checkouts. `?path=` names a worktree; without it, the project's folder. |
| `POST /api/local-services/{name}/start` | Start it and what it depends on → its `status`. Already running: unchanged. |
| `POST /api/local-services/{name}/stop` | Stop its process group (SIGTERM, then SIGKILL after 5 s) → `status`. |
| `POST /api/local-services/{name}/restart` | → `status` |
| `GET /api/local-services/{name}/logs?since=&last=&wait=` | `{lines:[{seq, at, stream, text}], seq, run, status}`. `run` changes when the hub restarts, and `seq` then counts from the start again: ask without `since`. Lines after `since`, at most `last` (default 200). With `wait=N` (max 30 s) the request is held until a new line arrives. Secret values are already replaced. |

The `local_service` event on `/api/events` carries a `status` whenever a service starts, becomes ready, stops or exits.

## Resources (`/api/resources`)

[Resources on demand](../guide/resources.md): software the hub's machine runs for agents.

| Route | |
|---|---|
| `GET /api/resources` | `{resources:[…], config_error, config_file, text}`. Each resource: `{name, title, running, starting_since, started_by_gittem, manage, idle_minutes, can_start, commands, leases:[{owner, agent, project, cwd, since, last, ends_at}], kept, ran_ms_24h, log:[{at, what}]}`. `running` is null when it couldn't be checked. `owner` is a session id, or `cli` or `gui` for a person. `kept`: what runs in it that agents' commands didn't start, which keeps it running. |
| `POST /api/resources/{name}/need` | `{session?, agent?, cwd?, wait_ms?, start?}`: hold the session's lease (without a session, the CLI's), start it if it isn't running, and wait up to `wait_ms` → `{name, title, known, ready, started, starting, waited_ms, text}`. The hooks call this before a command that needs it. |
| `POST /api/resources/{name}/ran` | `{session}`: after the command; the hub reads what runs in the resource, and what was created since the session asked counts as agents'. |
| `POST /api/resources/{name}/start` | `{by: "cli" \| "gui"}`: start it now → `{text}` |
| `POST /api/resources/{name}/stop` | `{by}`: stop it now, whoever started it → `{text}` |
| `GET /api/config?project=&path=` | The settings files ([`gm config`](cli.md#gm-config)) of the project, or of the checkout at `path`, and of the hub's machine: `{file, sections, old, problems, user: {file, exists, old, problems}, text}` |
| `GET /api/memory` | What the hub may use of its machine's memory: `{setting, allowed_mb, used_mb, machine_mb, over, projects:[{id, name, text, asleep, unused_ms}], all, error, text}`. A project's `text` says where its files' text is: `memory` or `disk`; null when its index isn't in memory. `over`: the projects in use need more than allowed. `all` is the hub with everything it started: `{now, cache_mb, days:[{peak, hub_mb, cache_mb}]}`, up to 14 days, the latest first; null until the hub first looked. `now` and `peak` (when the day's total was highest) are `{at, hub_mb, checkers_mb, commands_mb, programs:[{name, count, mb}]}`. A day's `hub_mb` and `cache_mb` are the highest of that day, each by itself. `cache_mb` is the files the system keeps in memory for them, and null except for a hub that runs as a service of its own on Linux. |
| `PUT /api/memory` | `{memory: "auto" \| "2 GB" \| "10%"}`: set it, for a person only → the same as `GET` |

The `resources` event on `/api/events` says the list or the memory setting changed.

## MCP tools (`gm mcp`)

`gm mcp` is a stdio MCP server that calls this API. Every tool, with its parameters and an example, is in [mcp.md](mcp.md). `POST /mcp`, outside `/api`, serves the ones that read code [over HTTP](mcp.md#over-http).

References in the code index are name-based for now. Precise references from SCIP or LSP come later, and the GUI says so.
