# Hub API reference

The hub (`gm hub`) serves the web GUI and this API on `127.0.0.1:7420` by default. This is the contract the GUI, `gm mcp` and `gm wait` use. For what each feature is for, see the [guide](../README.md#guide). For the agent-facing tools built on top of this API, see [mcp.md](mcp.md).

## Auth

Every `/api/*` route needs the hub token, in one of two places:
- the header `Authorization: Bearer <token>`
- the query string `?token=<token>`. The SSE stream (`/api/events`) uses this form, because `EventSource` can't set headers.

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
  gittem_used_mb: number;// space used by gittem on this node (snapshots, workspaces, cache)
  tools: string[];       // detected: git, cargo, node, pnpm, python3, uv, go, docker
  agents: string[];      // detected coding agents: claude, codex, opencode, gemini
  workdir: string | null;// where jobs run; null = jobs sync a repo snapshot from the hub
  version: string;
  connected_at: number;  // ms epoch
  last_seen: number;     // ms epoch
  running_jobs: number;
  labels: string[];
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
  selection?: { base: string | null; base_sha: string | null; rev: string | null; changed_files: number; tests: number; tests_total: number; full_suite: string | null; uncovered: number; analyze_ms: number };
}

interface Project {
  id: string;              // slug, e.g. "acme-api"
  name: string;
  path: string;            // canonical folder on the hub's machine
  added_at: number;
  default: boolean;        // the --repo project, else the first one
  status: "pending" | "indexing" | "ready" | "error";
  error: string | null;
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
| GET | `/api/hub` | `{ name, version, repo: { path, name } \| null, projects: Project[], default_project: string \| null, started_at, token_hint }` (`repo` is the default project) |
| GET | `/api/projects` | `{ default: string \| null, projects: Project[] }` |
| POST | `/api/projects` | body `{ path: string, name?: string }` → `201 Project` (indexing starts in the background). `400 { error }` if the path is not absolute, doesn't exist, is a file, or is `/` or the home folder itself; `409 { error }` if already added. `~/` is expanded. |
| DELETE | `/api/projects/:id` | `Project`. Only forgets the project; never touches files. |
| POST | `/api/projects/:id/reindex` | `Project` after reindexing |
| GET | `/api/rules?project=` | `RulesReport`: agent instruction files, per-agent coverage, findings, unified rules (see below) |
| GET | `/api/checks?project=&mode=tree\|change&base=` | `CheckReport`: runs the enforced rules in `.gittem/checks.yaml` (see below). `400` for another mode. |
| POST | `/api/checks/run` | body `{ project?, mode?, base? }` → `CheckReport`, and sends a `checks` event |
| GET | `/api/mcp?project=` | `McpReport`: MCP servers configured per agent. Env and header **values are never returned**, only names. |
| GET | `/api/nodes` | `Node[]` (online first) |
| GET | `/api/jobs` | `Job[]` (newest first) |
| POST | `/api/jobs` | body `{ command: string, node: "auto" \| <node id>, sync?: boolean, project?: string }` → `Job`, or `400 { error }`. The job runs in the node's `--workdir` only if that is the project's path; otherwise the node syncs the project into `~/.gittem/node/<name>/snapshots/<project>` with `/api/repo/sync` (only changed files move; files deleted on the hub are deleted on the node). `git` commands need a node whose workdir is the project. With `affected: true` (or `{ base?, depth? }`) the hub runs [change impact](#change-impact-apicodechanges) on the project and the job runs only the affected tests: `command` is then optional, a template where `{tests}` becomes the selected paths (e.g. `uv run pytest -q {tests}`); without it the suggested commands run in turn. The `Job` carries `selection`. When nothing is affected no job is created: `200 { skipped: true, reason, selection }`. |
| GET | `/api/jobs/:id?wait=` | `{ job: Job, logs: JobLogLine[] }`. With `wait=N` (seconds, max 60) the request is held until the job finishes or N seconds pass (long-poll). |
| POST | `/api/jobs/:id/cancel` | `Job` |
| GET | `/api/code/summary` | `{ repo, files, symbols, edges, languages: Record<string, number>, indexed_at, duration_ms, reparsed }` (`reparsed`: files parsed by the last build; reindex re-parses only files whose size or mtime changed) |
| GET | `/api/code/files` | `{ path, lang, symbols, lines, fan_in, fan_out }[]` |
| GET | `/api/code/file?path=` | `{ path, lang, content, symbols: Symbol[] }` |
| GET | `/api/code/symbols?q=&limit=` | `Symbol[]` (fuzzy by name; empty q = top symbols). Symbol ids are stable across reindexes (a hash of path, container, name and kind). |
| GET | `/api/code/references/:id?limit=&all=` | `{ symbol, total, unlinked, references: { path, line, col, snippet, in_symbol, in_id, linked }[] }`. Uses of the name, linked ones (files importing the definition's file) first; `all=true` includes unlinked same-name matches |
| GET | `/api/code/map?dir=&budget=&tests=` | `{ map }`: the most-depended-on files under `dir` with their main symbols' signatures, as text within `budget` bytes |
| GET | `/api/code/ast?pattern=&lang=&path=&limit=&tests=` | ast-grep structural search: `{ total, files_matched, files_scanned, files_considered, languages, matches: { path, line, end_line, text, vars }[], not_valid_in, ms }` |
| GET | `/api/code/symbols/:id` | `{ symbol, total_references, references: { path, line, col, snippet }[] (first 200), impacted_files: string[] }` |
| GET | `/api/deps?rescan=` | `DepsInventory` (see [Dependencies](#dependencies-apideps)). Answers from the lockfiles at once; registry facts arrive in the background (`enrichment.status: "running"`, then a `deps` event). |
| GET | `/api/deps/package?purl=` | `{ component, class_label, findings, other_versions, releases: { total, versions[] } \| null, project_license }`: one package, with its release history (fetched on demand, cached 1 h) |
| GET | `/api/deps/sbom?format=cyclonedx\|spdx` | The SBOM as a JSON attachment (CycloneDX 1.6 or SPDX 2.3) |
| GET | `/api/design` | `DesignSystem` (see [Design system](#design-system-apidesign)): per UI app, libraries, tokens, components with variants and usage, `preview_url` while a gallery runs |
| GET | `/api/design/guide?app=&component=` | `{ markdown, checks, existing }`: DESIGN.md for agents and the checks that enforce it; with `component`, `{ components: [...] }` |
| POST | `/api/design/guide` | Writes `DESIGN.md` at the project root (409 if a hand-written one exists) |
| POST / DELETE | `/api/design/preview?app=` | Starts (`{ url, startup_ms }`) or stops the live component gallery of one app |
| GET | `/api/code/changes?base=&rev=&depth=&sources_only=&mentions=` | `ImpactReport` (see below): changed symbols, impacted files, tests to run and commands |
| GET | `/api/code/graph` | `{ nodes: { id, lang, symbols, fan_in }[], edges: { source, target, weight }[] }` (file-level dependency graph) |
| POST | `/api/code/reindex` | summary |
| GET | `/api/repo/snapshot?project=` | `.tar.gz` of the whole project (legacy; nodes use `/api/repo/sync`) |
| POST | `/api/repo/sync?project=` | body `{ base?: manifestId, have?: Record<path, hash>, dirty?: string[] }` → `.tar.gz` of the files that differ, whose last entry `.gittem-sync-meta.json` holds `{ manifest, files, deleted, total, full }`. `409 { need: "have" }` when the hub doesn't remember `base` (e.g. after a restart): resend with `have`. |
| GET | `/api/worktrees?project=` | Worktrees, see [Worktrees](#worktrees-apiworktrees) |
| GET | `/api/conflicts?project=&paths=&here=&summary=` | Conflict report, see [Conflicts](#conflicts-before-they-happen-apiconflicts). With `summary=true`, only per-work risk counts (about 10 KB instead of about 500 KB on the monorepo) |
| GET | `/api/attention?project=` | Counts of what needs attention across features, for Home and the sidebar. See [Attention](#attention-apiattention) |
| GET / POST | `/api/watches?project=` | List watches and recent events, or add one. See [Watches](#watches-wake-an-agent-when-something-happens-apiwatches) |
| DELETE | `/api/watches/:id` | `{ removed: id }`, or `404` |
| GET | `/api/watch/events?watch=&since=&wait=` | Long-poll for a watch's events (`wait` up to 600 s) |
| GET | `/api/forge?project=&refresh=` | GitHub mirror, see [GitHub](#github-apiforge) |
| GET | `/api/services?project=` | System map, see [Services](#services-apiservices) |
| GET | `/api/comments?project=` | Comment analysis, see [Comments](#comments-apicomments) |
| GET | `/api/deadcode?project=` | Unused code, see [Dead code](#dead-code-apideadcode) |
| GET | `/api/context-quality?project=` | Context quality score, see [Context quality](#context-quality-apicontext-quality) |
| GET | `/api/nodes/connect` | WebSocket that nodes (`gm node`) connect to. Not for clients. |
| GET | `/api/events?token=` | SSE stream |

Every `/api/code/*` route and `/api/repo/snapshot` take an optional `?project=<id>`; without it they use the default project, so clients older than projects keep working. Unknown project → `404`, no projects → `503`.

Projects persist in `$GITTEM_HOME/hub-projects.json` (`GITTEM_HOME` defaults to `~/.gittem`). `gm hub --repo PATH` adds PATH as a project if needed and makes it the default.

Each SSE event has a name and a JSON payload:

| Event | Payload |
|---|---|
| `node` | `Node` (any change, including going offline) |
| `job` | `Job` |
| `job_log` | `{ job_id, line: JobLogLine }` |
| `code` | the summary plus `project` (id), sent after a reindex |
| `project` | `Project` (added, indexing started/finished/failed, became default) |
| `project_removed` | `{ id, default }` (`default` is the new default project id) |
| `checks` | `{ project, mode, ok, summary, checked_at }`, sent after `POST /api/checks/run` and after each reindex of a project that has a checks file |
| `deps` | `{ project, status, vulnerable }` when registry lookups finish, or `{ project, status: "failed", error }` |
| `worktree` / `worktree_removed` | a worktree changed or went away |
| `conflicts` | the conflict report summary for a project, after each pass |
| `watch` / `watch_removed` | a watch was added (the watch) or removed (`{ id }`) |
| `watch_event` | an event fired for one or more watches |

## Change impact (`/api/code/changes`)

Also behind `POST /api/jobs` with `affected`, `gm test --affected [--cmd "… {tests}"] [--plan --json]` on the command line, and the MCP `run_job` tool's `affected` flag. A run is the **full suite** (`full_suite` says why; `{tests}` becomes empty so the runner uses its own defaults) when a root file that can affect any test changes: lockfiles, `pyproject.toml`, `package.json`, `Cargo.toml`, `go.mod`, root `conftest.py`, pytest/tox config. A changed `conftest.py` deeper down selects its whole directory.

Diffs the working tree against the base (`base`, default main/master, merge-base with HEAD; untracked files count as added) or one commit (`rev`, against its parent), then:

1. **Changed symbols**: symbols whose lines overlap a hunk, closed over same-file callers (a function calling a changed helper counts as changed).
2. **Impacted files, depth 1**: files using a changed symbol's name. Names with more than 3 definitions only count in files that already depend on the changed file. Test files that mention a changed module (dotted import path, `dir/file` path, a distinctive file name, or a changed config file's path) are impacted too (`mentions=false` turns that off).
3. **Depth 2+** (`depth`, default 2, max 6): files depending on impacted non-test files.
4. **Tests**: changed test files plus impacted ones; **packages**: the nearest `Cargo.toml` / `package.json` / `pyproject.toml` / `go.mod` of each changed or impacted file; **commands**: `pytest <tests>`, and the test command of each affected Cargo, Go or (when one of its tests is selected) npm package.

`sources_only=true` ignores changes to test files (used to evaluate selection on history: [`bench/impact_real.py`](../../bench/impact_real.py)).

```ts
type ImpactReport = {
  git: boolean; base?: string; base_sha?: string; base_note?: string; rev?: string; depth: number
  changed: { path: string; status: "added" | "modified" | "deleted"; ranges: [number, number][]; symbols: { id: string; name: string; kind: string; line: number }[]; test: boolean }[]
  impacted_total: number
  impacted: { path: string; depth: number; via: string; test: boolean }[]   // closest first, max 300
  tests: string[]; tests_total: number
  packages: { dir: string; kind: "cargo" | "npm" | "python" | "go"; name?: string; command?: string; changed: number; impacted: number }[]
  commands: string[]
  full_suite: string | null // why the whole suite should run, if it should
  uncovered: string[] // changed code in languages the index doesn't parse (C#, Java, ...): not traced to tests
  duration_ms: number
}
```

## Dependencies (`/api/deps`)

Shown on the **Dependencies** page (`/dependencies`).

One inventory of every third-party package the project's lockfiles pin: `uv.lock`, `requirements*.txt` (pinned `==`), `Cargo.lock`, `pnpm-lock.yaml`, `package-lock.json`, NuGet `packages.lock.json`, `go.sum` (+ `go.mod` for direct). `yarn.lock`, `poetry.lock` and others are listed in `unsupported`. The same package pinned by several lockfiles is one component (`lockfiles` lists them). Workspace, path and git packages (your own code) are not components.

- **direct / dev**: required by one of the project's own packages; dev-only when reachable only from dev groups / devDependencies.
- **License**: SPDX expression, from the lockfile (npm), the installed metadata (`.venv` dist-info, `node_modules`), the local Cargo / Go / NuGet caches, else the registry. Classes: `public_domain`, `permissive`, `weak_copyleft` (LGPL, MPL, EPL), `strong_copyleft` (GPL), `network_copyleft` (AGPL), `restricted` (SSPL, BUSL, Elastic, PolyForm, CC-BY-NC), `unknown`. An OR picks the least restrictive choice, an AND the most.
- **License findings** (`findings`) check each package against the project's license (LICENSE file, `Cargo.toml`, `pyproject.toml` or `package.json`; none means all rights reserved) and `.gittem/licenses.yaml`:

```yaml
project: MIT              # if no LICENSE file says it
distribution: distributed # distributed (default) | saas | internal
allow: [MIT, Apache-2.0, BSD-3-Clause, ISC]  # optional: anything else is an error
deny: [AGPL-3.0-only]
ignore: [some-package]    # reviewed exceptions (names or purls)
```

  Errors: strong copyleft in a non-GPL project that ships (warning for `saas`, info for `internal`), network copyleft anywhere but an AGPL project, restricted terms, denied or not allowed licenses. Warnings: unknown licenses, LGPL in shipped code. Dev-only packages are one step softer. This is guidance, not legal advice.
- **Registry facts** (online, public-registry packages only, never your private ones): `published_at`, `latest`, `deprecated`, `repo` from [deps.dev](https://deps.dev); `vulns` from [OSV](https://osv.dev), matched to the exact version, with the fix for the installed version's range (`fixed`). Cached on disk under `~/.gittem/cache/deps/`, refreshed after 12 h. `GITTEM_OFFLINE=1` turns lookups off.
- CLI: `gm deps [--offline] [--json] [--check [--fail-on high]]` (exit 1 on license errors or vulnerabilities at or above `--fail-on`), `gm sbom --format cyclonedx|spdx [-o file] [--offline]`. MCP: `dependencies { name?, filter? }`.

```ts
interface DepComponent {
  purl: string; ecosystem: "pypi" | "npm" | "cargo" | "golang" | "nuget"; name: string; version: string
  direct: boolean; dev: boolean; public: boolean; lockfiles: string[]; required_by: string[] // "(project)" = your own packages
  hash?: [alg: string, hex: string]; license?: string; license_class: LicenseClass; license_source?: string
  published_at?: string; latest?: string; latest_published_at?: string; deprecated?: string; repo?: string
  vulns?: { id: string; aliases: string[]; summary: string | null; severity: string | null; fixed: string | null; published: string | null; url: string }[]
}
```

## Daemon: watching, not rescanning

The hub watches every project and its git worktrees (FSEvents / inotify). A change that isn't
ignored (`.gitignore` files at any depth, node_modules, build output) reindexes the project once
writes go quiet (0.8 s; 5 s at most during a burst). Agent rules, MCP configs, the checks run,
the design system and the services map are recomputed with the index and served from it, so
`/api/rules`, `/api/mcp`, `/api/checks`, `/api/design` and `/api/services` never scan on a
request. A `code` event tells open pages to re-read.

## Stale and inconsistent agent context (in `/api/rules`)

`GET /api/rules` also checks every instruction file (CLAUDE.md, AGENTS.md, rules dirs, Claude
commands and skills) against the repo and adds findings of three kinds:

- `stale`: paths that don't exist (gitignored and generated paths are skipped); commands
  whose package.json script, make target, just recipe or Python tool doesn't exist; function
  names (`name()`, or imported in a code block) that no file in the index contains; standing files
  unchanged for 120+ days while 200+ commits landed in what they cover.
- `inconsistent`: a package manager with no lockfile in the repo, a Node/Python/Go/Rust version that
  contradicts `.nvmrc`, `.python-version`, `.tool-versions`, `engines`, `requires-python`,
  `go.mod` or `rust-toolchain`, or files for the same folder that disagree on a version.
- `bloat`: an agent loading over 40 KB of standing instructions every session.

Each finding lists the lines (`rules[].path/line/text`). The MCP tool `agent_rules` returns them too.

## Comments (`/api/comments`)

Shown on the **Comments** page (`/comments`).

`GET /api/comments?project=` analyzes every comment in the indexed code (computed with the index,
served from cache): comment density, doc coverage of public code (with the most used undocumented
names), TODO/FIXME/HACK/XXX/BUG markers (with owner and issue ref), placeholders left in place of
code ("… rest of the code unchanged", "implement later"), commented-out code blocks, lint and
type-check suppressions by kind and rule (eslint-disable, noqa, type: ignore, ts-ignore,
`#[allow]`, `#pragma warning disable`, nolint…), comments that name functions no longer in the
code, and per-folder totals. `without_tests` repeats the totals without test files. MCP tool:
`comments {kind?, path?, tests?}`.

## Worktrees (`/api/worktrees`)

Shown on the **Worktrees** page (`/worktrees`).

`GET /api/worktrees?project=` lists every git worktree of the project with: branch, HEAD
subject, ahead/behind the default branch, uncommitted changes (first 50 files), last write
(from the watcher), `active` (written to in the last 2 min), the agent that made it (from its
location: Claude Code, Codex, Conductor, Cursor, Orca, pico, …) and its pull request (open,
draft, merged or closed, looked up by branch name). Updates stream as `worktree` and
`worktree_removed` events. git runs read-only (`GIT_OPTIONAL_LOCKS=0`, `core.fsmonitor=false`).

## GitHub (`/api/forge`)

Shown on the **Pull requests** page (`/pulls`).

`GET /api/forge?project=[&refresh=true]` reads the project's forge (GitHub, from its `origin`
remote; a clone of a local checkout follows that checkout's origin): open and recently
merged/closed pull requests, CI/CD workflow runs, open issues and project boards (open items per
status column). Cached for 60 s and refreshed in the background; every project is read once when
the hub starts. Credentials: `GITHUB_TOKEN`, `GH_TOKEN`, or the `gh` CLI; `auth` says which (`env` /
`gh`), never the token. On failure `error` is set and the last good data is kept.

```ts
interface ForgeView { repo: { provider: "github"; host; owner; name; web_url } | null; auth: "env" | "gh" | null;
  error: string | null; fetched_at: number; duration_ms: number;
  open_pulls: ChangeRequest[]; open_pulls_total: number; recent_pulls: ChangeRequest[];
  runs: PipelineRun[]; issues: Issue[]; issues_total: number; boards: Board[] }
```

Boards need the `read:project` scope (`gh auth refresh -s read:project`); without it the rest works.
MCP: `github {kind?: pulls|runs|issues|boards, q?, project?}`.

## Onboarding (`gm init`, `gm onboard`)

- `gm init [path] [--name] [--no-hub]`: a new project: `git init -b main`, `.gittem/project.yaml`,
  `.gittem/checks.yaml` (empty, with an example), `AGENTS.md`, `CLAUDE.md` (`@AGENTS.md`),
  `.gitignore`; then adds it to the hub (`GITTEM_HUB`, token from `GITTEM_TOKEN` or
  `~/.gittem/hub.token`). Existing files are never overwritten. A folder that already has code is
  onboarded instead; a folder that is already a gittem project just reports its status.
- `gm onboard [path] [--dry-run] [--json] [--no-hub]`: an existing repository: indexes it and
  reports git, the GitHub origin and sign-in, languages, test files and runners, CI/CD, agent rule
  files and gaps, checks (and how many prose rules could become checks), and the services map.
  Writes only `.gittem/project.yaml` (if missing) and adds the project to the hub.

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

Detected from the code, nothing to configure. Per UI app (a `package.json` with React, Vue, Svelte or Solid):

- **Libraries**: shadcn/ui (`components.json`), MUI, Chakra UI, Mantine, Ant Design, Radix, Base UI, Headless UI, React Aria, Tailwind CSS, Emotion, styled-components.
- **Tokens**: CSS custom properties in `:root`, `.dark` and `@theme` blocks (light and dark values), and W3C `*.tokens.json` files. Themes kept in code (MUI, Chakra) are pointed to (`theme_file`), not parsed.
- **Components**: exported PascalCase components. `primitive` = in the UI kit folder (the shadcn `ui` alias, or `components/ui`); `composite` = other shared components under `components/`, ranked by `used_by` (how many files import them). `variants` come from `cva(...)` definitions; Storybook stories are linked by file name.
- **Guidance**: `DESIGN.md`, `STYLEGUIDE.md` and friends in the repo or the app. A generated guide says to read the team's own guide first.

**Live previews** render the real components with the app's own Vite: gittem writes a small gallery into `<app>/node_modules/.gittem/preview` (never into tracked files), merges the app's `vite.config.*` (aliases, plugins, Tailwind via `@source`), imports its global CSS and serves it on `127.0.0.1`. Every `cva` variant is shown side by side; the usual primitives (menus, selects, dialogs, tabs, tooltips, sheets, cards, tables, …) render as small interactive compositions. `?only=Button,Card` and `?theme=dark` select; the GUI syncs the theme by `postMessage`. Previews need a Vite app with its dependencies installed (`preview_blocker` says why not otherwise); Next.js apps: use Storybook for now.

CLI: `gm design [--json]`, `gm design --write` (DESIGN.md + suggested checks: no literal colors outside the UI kit and theme, `Button` instead of raw `<button>`), `gm design --preview web [--port 7430]`. MCP: `design_system { app?, component? }`.

## Agent rules and MCP configs (`/api/rules`, `/api/mcp`)

Shown on the **Agent context** page (`/context`): Rules, Files, Coverage, Findings and MCP servers tabs.

`GET /api/rules` scans the project for every agent's instruction files: `CLAUDE.md` / `CLAUDE.local.md` / `AGENTS.md` / `GEMINI.md` in any directory (nested ones are scoped to their dir), `.cursorrules`, `.cursor/rules/**/*.mdc|md`, `.github/copilot-instructions.md`, `.github/instructions/*.instructions.md`, `.windsurfrules`, `.windsurf/rules/*`, `.clinerules` (file or dir), `.continue/rules/*`, `.junie/guidelines.md`, `.roo/rules*/`, `.roorules`, `CONVENTIONS.md`, `.claude/commands/*`, `.claude/skills/*/SKILL.md`. It respects `.gitignore` and the index's skip dirs, but still finds gitignored `CLAUDE.local.md`.

```ts
interface RulesReport {
  project: string; root: string; scanned_at: number; duration_ms: number;
  files: { path; kind; kind_label; agents: AgentId[]; scope; size; lines; headings; rules: { text, norm, line, section }[];
           symlink_to; is_pointer; on_demand; personal; applies_to; always_apply; description; content }[];
  agents: { id: AgentId; name; reads; files: string[]; rules: number; missing: number; has_instructions: boolean; note }[];
  findings: Finding[];   // kind: missing | drift | conflict | duplicate | pointer | uncovered
  pointers: { from; to; kind: "symlink" | "import" | "reference" }[];
  unified: { text; norm; scope; sources: { path, line, text }[]; agents: AgentId[]; missing_for: AgentId[]; enforced_by: string[] }[];
  checks: { found: boolean; path: ".gittem/checks.yaml"; defs: CheckDef[]; errors: number; enforced_rules: number };
  suggested_checks: { rule; scope; sources: RuleRef[]; id; kind: CheckKind; confidence: "high" | "medium"; yaml: string; explain: string }[];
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

`command` has secret-looking arguments replaced with `‹redacted›`; `url` drops credentials and query values.

Each rule in `files[].rules` and each entry in `unified` has `enforced_by`: the ids of the checks that enforce it. A check enforces a rule when its `source` (`AGENTS.md:12`) names the rule's file and line, or when its `description` says the same thing. `suggested_checks` holds draft checks, as YAML ready to paste, for the prose rules that aren't enforced yet but could be checked by machine.

## Enforced rules (`.gittem/checks.yaml`)

The file format and the rule kinds are documented in [checks.md](checks.md). The same engine runs in `gm check`, `GET /api/checks` and the MCP tool `check_changes`.

```ts
type CheckKind = "forbid_pattern" | "require_pattern" | "forbid_import" | "require_file" | "forbid_file" | "max_lines" | "immutable" | "command";
interface CheckDef { id; description; kind: CheckKind; severity: "error" | "warn"; paths: string[]; except: string[];
                     source: string | null; enabled: boolean; line: number | null /* in the YAML */; params: object }
interface CheckReport {
  project; root; config_path: ".gittem/checks.yaml"; config_found: boolean;
  mode: "tree" | "change";            // "change" falls back to "tree" outside git or with an unknown base (see base_note)
  git: boolean; base: string | null; base_sha: string | null /* merge-base */; base_note: string | null;
  changed_files: string[] | null;     // change mode only
  files_scanned; checked_at; duration_ms;
  parse_errors: { line: number | null; column: number | null; check: string | null; message }[];
  checks: (CheckDef & { status: "pass" | "fail" | "skipped" | "disabled" | "planned"; note: string | null;
           files_checked; violation_count; violations: { path; line: number | null; excerpt: string | null; message }[] /* max 200 */;
           duration_us })[];
  summary: { checks; passed; failed; errors; warnings; skipped; violations };
  ok: boolean;                        // no parse errors and no failing `error` check
}
```

`command` checks are listed with the status `planned`. The hub never runs a command on request.

## Attention (`/api/attention`)

Shown on **Home** (`/`) and as the sidebar's counts. One call returns a count per feature, each read from that feature's own cache, so the call is cheap (p95 0.3 ms warm). A part that isn't ready within 400 ms is `null` and keeps computing in the background; the GUI polls again every 4 s until no part is `null`, then once a minute.

```ts
{
  project: string
  conflicts: { high, low, rebase, hotspots, work, computed_at } | null
  worktrees: { total, active, dirty, merged }
  watches: { active, events_24h, last: WatchEvent | null }
  pulls: { open, failing, changes_requested, approved, runs_failed, runs_running, issues } | null  // null: no GitHub repo
  context: { score, stale, inconsistent, tokens, violations, day } | null  // last daily snapshot
  deps: { vulnerable, license_errors, license_warnings, deprecated, outdated } | null  // last inventory, however old
  dead_code: { symbols, files, lines } | null
  comments: { todo, commented_out, suppressions, stale_refs } | null
}
```

`GET /api/conflicts?summary=true` gives `{ project, computed_at, work: [{ id, kind, pr, branch, high, low, rebase }] }`, only for work with some risk. Worktree and Pull request rows use it for their conflict badges.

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
- `overlaps[]`: pairs of work, as `risk: high` (same lines, or both add a file differently) or `low` (different parts of a file). A file where one side already conflicts with its target is marked `rebase`.
- `hotspots[]`: files three or more pieces of work change. Each comes with advice for its kind: lockfile, changelog, generated, registry, migration or plain file.
- `in_flight`: path → work, used for "who else is editing this file".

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
- `ci_failed`, `ci_passed`
- `approved`, `changes_requested`
- `conflict`: a new high-risk overlap or rebase conflict for that work
- `base_moved`
- `job_failed`, `job_succeeded`

Where events come from:

- **GitHub:** transitions between snapshots of the PR and run data. Watched projects poll every 30 s. A watched PR that isn't open is looked up by number, so watching an already-merged PR fires at once.
- **Local:** the conflict report and the job system.

Ways to be woken:

- **Long-poll:** `GET /api/watch/events?watch=<id>&since=<seq>&wait=<s>` (≤ 600 s).
- **Wake command:** the watch's `wake` runs as a job. The event is passed in `$GITTEM_EVENT_KIND`, `$GITTEM_PR`, `$GITTEM_EVENT_SEQ` and `$GITTEM_EVENT_B64` (base64 JSON), never pasted into the command. Wake jobs don't trigger watches themselves.
- **SSE:** `watch_event`.

Endpoints:

- `POST /api/watches` `{pr?, branch?, worktree?, events?, wake?, node?, once?, hours?, label?}`
- `GET /api/watches` lists watches and recent events.
- `DELETE /api/watches/{id}`

Watches are kept in `hub-watches.json` and expire after `hours` (default 24, max 168).

`gm wait --pr 123 --until merged,ci` blocks until the event, prints it and exits:

- 0 on the event
- 2 if it was a failure (CI failed, changes requested, a conflict)
- 124 on `--timeout`

It survives hub restarts. Run it as a background command and the agent is resumed when it exits. Measured: a job failure woke `gm wait` in 0.21 s, and watching an already-merged monorepo PR fired at once.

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

The body limit on cache routes is 2 GiB.

## MCP tools (`gm mcp`)

`gm mcp` is a stdio MCP server that calls this API. Every tool, with its parameters and an example, is in [mcp.md](mcp.md).

References in the code index are name-based for now. Precise references from SCIP or LSP come later, and the GUI says so.
