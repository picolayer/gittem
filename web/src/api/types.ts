// Types from docs/reference/api.md (the hub API contract).

export type NodeKind = "laptop" | "desktop" | "server" | "cloud"

export interface Node {
  id: string
  name: string
  kind: NodeKind
  status: "online" | "offline"
  hostname: string
  os: string
  arch: string
  cpus: number
  mem_total_mb: number
  cpu_usage: number
  mem_used_mb: number
  load: number
  /** Disk holding the node's gittem data. Missing or 0 on hubs older than the disk-usage API. */
  disk_total_mb?: number
  disk_used_mb?: number
  /** Space gittem itself uses on this node: snapshots, workspaces, cache. */
  gittem_used_mb?: number
  tools: string[]
  agents: string[]
  workdir: string | null
  version: string
  connected_at: number
  last_seen: number
  running_jobs: number
  labels: string[]
  /** Recent CPU / memory use in percent, oldest first (a heartbeat every 2 s). Missing on older hubs. */
  cpu_history?: number[]
  mem_history?: number[]
}

export type JobStatus =
  "queued" | "running" | "succeeded" | "failed" | "cancelled"

export interface Job {
  id: string
  command: string
  node_id: string
  node_name: string
  placement: "auto" | "manual"
  placement_reason: string
  status: JobStatus
  exit_code: number | null
  created_at: number
  started_at: number | null
  finished_at: number | null
  sync: boolean
  log_lines: number
  /** Project the job ran in. Missing on hubs older than projects. */
  project?: string | null
  project_name?: string | null
  /** Affected-tests jobs: what the change selected. */
  selection?: JobSelection
  /** The agent that asked for it; missing or null: a person. */
  agent?: string | null
  /** Secrets stage the command ran with. */
  stage?: string | null
}

export interface JobSelection {
  base: string | null
  base_sha: string | null
  rev: string | null
  changed_files: number
  /** Test paths run; 0 on a full-suite run. */
  tests: number
  tests_total: number
  full_suite: string | null
  uncovered: number
  analyze_ms: number
}

export interface JobLogLine {
  seq: number
  stream: "stdout" | "stderr" | "system"
  text: string
  ts: number
}

/** `Symbol` in API.md; renamed to avoid shadowing the JS global. */
export interface CodeSymbol {
  id: string
  name: string
  kind: string
  lang: string
  path: string
  line: number
  end_line: number
  container: string | null
}

export interface HubInfo {
  name: string
  version: string
  /** The default project, for clients older than projects. */
  repo: { path: string; name: string } | null
  projects?: Project[]
  default_project?: string | null
  started_at: number
  token_hint: string
}

export type ProjectStatus = "pending" | "indexing" | "ready" | "error"

export interface Project {
  id: string
  name: string
  /** Folder on the hub's machine. */
  path: string
  added_at: number
  default: boolean
  status: ProjectStatus
  error: string | null
  summary: CodeSummary | null
}

export interface CodeSummary {
  /** Set on `code` events: which project was reindexed. */
  project?: string
  repo: string
  files: number
  symbols: number
  edges: number
  languages: Record<string, number>
  indexed_at: number
  duration_ms: number
}

export interface CodeFileInfo {
  path: string
  lang: string
  symbols: number
  lines: number
  fan_in: number
  fan_out: number
}

export interface CodeFile {
  path: string
  lang: string
  content: string
  symbols: CodeSymbol[]
}

export interface SymbolReference {
  path: string
  line: number
  col: number
  snippet: string
}

export interface SymbolDetail {
  symbol: CodeSymbol
  references: SymbolReference[]
  impacted_files: string[]
}

export interface CodeGraph {
  nodes: { id: string; lang: string; symbols: number; fan_in: number }[]
  edges: { source: string; target: string; weight: number }[]
}

/** A project's remote on a forge (GitHub today). */
export interface ForgeRepo {
  provider: string
  host: string
  owner: string
  name: string
  web_url: string
}

export interface ChangeRequest {
  number: number
  title: string
  url: string
  author: string
  state: "open" | "draft" | "merged" | "closed"
  branch: string
  base: string
  created_at: string
  updated_at: string
  additions: number
  deletions: number
  review: "approved" | "changes_requested" | "review_required" | "none"
  checks: "success" | "failure" | "pending" | "none"
  labels: string[]
}

export interface PipelineRun {
  id: number
  workflow: string
  title: string
  url: string
  branch: string
  event: string
  status: string
  conclusion: string | null
  actor: string
  sha: string
  started_at: string
  updated_at: string
  number: number
}

export interface ForgeIssue {
  number: number
  title: string
  url: string
  author: string
  created_at: string
  updated_at: string
  labels: string[]
  assignees: string[]
  comments: number
}

export interface Board {
  title: string
  url: string
  number: number
  items: number
  columns: {
    name: string
    items: {
      title: string
      kind: "issue" | "pull_request" | "draft"
      number: number | null
      url: string | null
      state: string | null
    }[]
  }[]
}

export interface ForgeView {
  repo: ForgeRepo | null
  auth: "env" | "gh" | null
  error: string | null
  fetched_at: number
  duration_ms: number
  open_pulls: ChangeRequest[]
  open_pulls_total: number
  recent_pulls: ChangeRequest[]
  runs: PipelineRun[]
  issues: ForgeIssue[]
  issues_total: number
  boards: Board[]
}

/** One folder level of the dependency graph (`GET /api/code/graph?dir=`). */
export interface ModuleNode {
  id: string
  kind: "dir" | "file" | "outside"
  lang: string
  files: number
  symbols: number
  /** File-to-file links to and from the other nodes shown at this level. */
  uses: number
  used_by: number
  /** Links to and from files outside the folder being viewed. */
  outside_uses: number
  outside_used_by: number
}

export interface ModuleGraph {
  dir: string
  nodes: ModuleNode[]
  edges: { source: string; target: string; weight: number }[]
  hidden: number
  hidden_tests: number
}

export interface CreateJobRequest {
  command: string
  /** A node's id, or "auto" to let the hub pick one. */
  node: string
  sync?: boolean
  project?: string
  /** Run only the tests the change affects; `command` may use `{tests}` for the selected paths. */
  affected?: boolean | { base?: string; depth?: number }
  /** Run the command with this stage's secrets (`gm run --stage`). */
  stage?: string
}

/** POST /api/jobs with `affected` when no test is affected: no job is created. */
export interface SkippedJob {
  skipped: true
  reason: string
  selection: JobSelection
}

// ---- agent rules & MCP configs (GET /api/rules, GET /api/mcp) ----

export type AgentId =
  | "claude"
  | "codex"
  | "cursor"
  | "copilot"
  | "gemini"
  | "windsurf"
  | "cline"
  | "continue"
  | "junie"
  | "roo"
  | "aider"
  | "opencode"

export interface RuleItem {
  text: string
  norm: string
  line: number
  section: string | null
  /** Ids of checks in .gittem/checks.yaml that enforce this rule. */
  enforced_by: string[]
}

export interface RuleRef {
  path: string
  line: number
  text: string
}

export interface RuleFile {
  path: string
  kind: string
  kind_label: string
  agents: AgentId[]
  scope: string
  size: number
  lines: number
  headings: { level: number; text: string; line: number }[]
  rules: RuleItem[]
  symlink_to: string | null
  is_pointer: boolean
  on_demand: boolean
  personal: boolean
  applies_to: string | null
  always_apply: boolean | null
  description: string | null
  content: string | null
}

export type FindingKind =
  | "missing"
  | "drift"
  | "conflict"
  | "duplicate"
  | "pointer"
  | "uncovered"
  | "config"
  | "stale"
  | "inconsistent"
  | "bloat"

export interface Finding {
  kind: FindingKind
  severity: "warning" | "info"
  scope: string
  title: string
  detail: string
  present_in: string[]
  missing_for: AgentId[]
  missing_files: string[]
  rules: RuleRef[]
}

export interface AgentCoverage {
  id: AgentId
  name: string
  reads: string
  files: string[]
  rules: number
  missing: number
  has_instructions: boolean
  note: string | null
}

export interface UnifiedRule {
  text: string
  norm: string
  scope: string
  sources: RuleRef[]
  agents: AgentId[]
  missing_for: AgentId[]
  enforced_by: string[]
}

export interface RulesReport {
  project: string
  root: string
  scanned_at: number
  duration_ms: number
  files: RuleFile[]
  agents: AgentCoverage[]
  findings: Finding[]
  pointers: {
    from: string
    to: string
    kind: "symlink" | "import" | "reference"
  }[]
  unified: UnifiedRule[]
  checks: {
    found: boolean
    path: string
    defs: CheckDef[]
    errors: number
    enforced_rules: number
  }
  suggested_checks: SuggestedCheck[]
}

// ---- enforced rules (GET /api/checks) ----

export type CheckKind =
  | "forbid_pattern"
  | "require_pattern"
  | "forbid_import"
  | "require_file"
  | "forbid_file"
  | "max_lines"
  | "immutable"
  | "command"
  | "commit_message"

export interface CheckDef {
  id: string
  description: string
  kind: CheckKind
  severity: "error" | "warn"
  paths: string[]
  except: string[]
  source: string | null
  enabled: boolean
  /** Line of the check in .gittem/checks.yaml. */
  line: number | null
  params: Record<string, unknown>
}

export interface CheckViolation {
  path: string
  line: number | null
  excerpt: string | null
  message: string
}

export type CheckStatus = "pass" | "fail" | "skipped" | "disabled" | "planned"

export interface CheckResult extends CheckDef {
  status: CheckStatus
  note: string | null
  files_checked: number
  violation_count: number
  violations: CheckViolation[]
  duration_us: number
}

export interface CheckReport {
  project: string
  root: string
  config_path: string
  config_found: boolean
  mode: "tree" | "change"
  git: boolean
  base: string | null
  base_sha: string | null
  base_note: string | null
  changed_files: string[] | null
  files_scanned: number
  checked_at: number
  duration_ms: number
  parse_errors: {
    line: number | null
    column: number | null
    check: string | null
    message: string
  }[]
  checks: CheckResult[]
  summary: {
    checks: number
    passed: number
    failed: number
    errors: number
    warnings: number
    skipped: number
    violations: number
  }
  ok: boolean
}

export interface SuggestedCheck {
  rule: string
  scope: string
  sources: RuleRef[]
  id: string
  kind: CheckKind
  confidence: "high" | "medium"
  yaml: string
  explain: string
}

export interface McpServer {
  name: string
  agent: AgentId
  file: string
  transport: "stdio" | "http" | "sse"
  command: string | null
  url: string | null
  /** Names only; the hub never returns values. */
  env_keys: string[]
  header_keys: string[]
  disabled: boolean
}

export interface McpReport {
  project: string
  root: string
  scanned_at: number
  files: {
    path: string
    agents: AgentId[]
    servers: number
    error: string | null
  }[]
  agents_with_config: AgentId[]
  servers: McpServer[]
  matrix: {
    name: string
    agents: AgentId[]
    missing_for: AgentId[]
    variants: number
  }[]
  findings: Finding[]
}

// ---- dependencies (GET /api/deps, /api/deps/package, /api/deps/sbom) ----

export type LicenseClass =
  | "public_domain"
  | "permissive"
  | "weak_copyleft"
  | "strong_copyleft"
  | "network_copyleft"
  | "restricted"
  | "unknown"
export type Ecosystem = "pypi" | "npm" | "cargo" | "golang" | "nuget"

export interface DepVuln {
  id: string
  aliases: string[]
  summary: string | null
  /** critical | high | moderate | low, or e.g. "unmaintained" for informational advisories. */
  severity: string | null
  /** First fixed version for the installed one. */
  fixed: string | null
  published: string | null
  url: string
}

export interface DepComponent {
  purl: string
  ecosystem: Ecosystem
  name: string
  version: string
  direct: boolean
  dev: boolean
  public: boolean
  lockfiles: string[]
  required_by: string[]
  hash?: [string, string]
  license?: string
  license_class: LicenseClass
  license_source?: string
  published_at?: string
  latest?: string
  latest_published_at?: string
  deprecated?: string
  repo?: string
  vulns?: DepVuln[]
}

export interface LicenseFinding {
  severity: "error" | "warning" | "info"
  purl: string
  name: string
  version: string
  license: string | null
  class: LicenseClass
  rule: string
  message: string
}

export interface DepsInventory {
  project: { spdx: string | null; class: LicenseClass; source: string | null }
  distribution: string
  lockfiles: { path: string; ecosystem: Ecosystem; packages: number }[]
  unsupported: string[]
  components: DepComponent[]
  findings: LicenseFinding[]
  summary: {
    total: number
    direct: number
    dev: number
    by_ecosystem: Record<string, number>
    by_license_class: Record<string, number>
    license_known: number
    license_errors: number
    license_warnings: number
    vulnerable: number
    vulns: number
    vulns_by_severity: Record<string, number>
    outdated: number
    deprecated: number
  }
  /** none | running | done | partial | offline */
  enrichment: {
    status: string
    at: number | null
    looked_up: number
    duration_ms: number
    errors: string[]
  }
  duration_ms: number
}

export interface DepsPackage {
  component: DepComponent
  class_label: string
  findings: LicenseFinding[]
  other_versions: string[]
  releases: {
    total: number
    versions: {
      version: string
      published_at: string | null
      latest: boolean
      deprecated: boolean
    }[]
  } | null
  project_license: string | null
}

// ---- design system ----

export interface DesignToken {
  name: string
  kind: "color" | "radius" | "font" | "shadow" | "spacing" | "other"
  light: string | null
  dark: string | null
  source: string
}

export interface DesignVariantGroup {
  name: string
  options: string[]
  default: string | null
}

export interface DesignComponent {
  name: string
  path: string
  kind: "primitive" | "composite"
  parts: string[]
  variants: DesignVariantGroup[]
  stories: [string, string[]] | null
  used_by: number
}

export interface DesignApp {
  root: string
  name: string | null
  framework: string
  bundler: string
  shadcn: Record<string, unknown> | null
  css: string | null
  icon_library: string | null
  fonts: string[]
  tokens: DesignToken[]
  components: DesignComponent[]
  ui_dir: string | null
  libraries: string[]
  theme_file: string | null
  guidance: string[]
  storybook: boolean
  /** Why live previews can't run for this app (null: they can). */
  preview_blocker: string | null
  /** Set while the hub serves this app's live gallery. */
  preview_url: string | null
  /** Where components drift from the system. */
  issues: DesignIssue[]
}

export type DesignIssueKind =
  | "duplicate"
  | "merge"
  | "family"
  | "bypass"
  | "hardcoded"
  | "inline"
  | "unused"

export interface DesignIssue {
  kind: DesignIssueKind
  severity: "high" | "medium" | "low"
  title: string
  detail: string
  suggestion: string
  items: {
    name: string | null
    path: string
    used_by: number | null
    note: string | null
  }[]
  /** Things affected, when more than the items listed. */
  count: number
}

export interface WorktreeFile {
  status:
    "modified" | "added" | "deleted" | "renamed" | "untracked" | "conflicted"
  path: string
  staged: boolean
}

export interface Worktree {
  path: string
  main: boolean
  branch: string | null
  head: string
  head_subject: string
  head_time: number
  detached: boolean
  locked: boolean
  prunable: boolean
  base: string | null
  ahead: number
  behind: number
  changed: number
  staged: number
  untracked: number
  conflicted: number
  files: WorktreeFile[]
  last_activity: number | null
  active: boolean
  agent: string | null
  pr: {
    number: number
    title: string
    url: string
    state: string
    checks: string
  } | null
  checked_at: number
  error: string | null
}

export interface WorktreeFile {
  status:
    "modified" | "added" | "deleted" | "renamed" | "untracked" | "conflicted"
  path: string
  staged: boolean
}

export interface Worktree {
  path: string
  main: boolean
  branch: string | null
  head: string
  head_subject: string
  head_time: number
  detached: boolean
  locked: boolean
  prunable: boolean
  base: string | null
  ahead: number
  behind: number
  changed: number
  staged: number
  untracked: number
  conflicted: number
  files: WorktreeFile[]
  last_activity: number | null
  active: boolean
  agent: string | null
  pr: {
    number: number
    title: string
    url: string
    state: string
    checks: string
  } | null
  checked_at: number
  error: string | null
}

export interface DesignSystem {
  apps: DesignApp[]
  guidance: string[]
  duration_ms: number
}

export interface DesignGuide {
  markdown: string
  checks: string
  existing: "generated" | "custom" | null
}

export type UnitKind =
  | "service"
  | "web-app"
  | "mobile-app"
  | "desktop-app"
  | "lambda"
  | "job"
  | "tool"
  | "database"
  | "cache"
  | "queue"
  | "container"

/** A deployable unit: a service, app, lambda, job, tool or infrastructure container. */
export interface ServiceUnit {
  id: string
  name: string
  kind: UnitKind
  runtime: string | null
  /** Folder the unit owns ("" = repo root); a lambda's handler file. */
  root: string
  entry: string
  /** docker, elastic-beanstalk, compose, lambda, vercel, image:<name> */
  deploy: string[]
  trigger: string | null
  group: string | null
  files: number
  /** GraphQL fields and HTTP routes it provides. */
  provides: number
}

export interface ServiceLink {
  from: string
  to: string
  kind: "api" | "depends_on" | "env"
  count: number
  via: string[]
}

export interface Topology {
  units: ServiceUnit[]
  links: ServiceLink[]
  stats: Record<string, number>
  duration_ms: number
}

// ---- comments analysis ----

export interface CommentItem {
  path: string
  line: number
  text: string
  test: boolean
}

export interface CommentMarker {
  kind: "TODO" | "FIXME" | "HACK" | "XXX" | "BUG" | "DEPRECATED" | "OPTIMIZE"
  path: string
  line: number
  text: string
  owner: string | null
  issue: string | null
  test: boolean
}

export interface CommentedOutBlock {
  path: string
  line: number
  end_line: number
  lines: number
  preview: string[]
  test: boolean
}

export interface CommentSuppression {
  kind: string
  path: string
  line: number
  rules: string[]
  text: string
  test: boolean
}

export interface CommentTotals {
  files: number
  code_lines: number
  comment_lines: number
  markers: number
  placeholders: number
  commented_out: number
  suppressions: number
  stale_refs: number
  public: number
  documented: number
}

export interface CommentDirStats {
  dir: string
  files: number
  code_lines: number
  comment_lines: number
  markers: number
  commented_out: number
  suppressions: number
  placeholders: number
  public: number
  documented: number
}

export interface CommentsReport {
  project: string
  files: number
  code_lines: number
  comment_lines: number
  doc_lines: number
  markers: CommentMarker[]
  marker_counts: Record<string, number>
  placeholders: CommentItem[]
  commented_out: CommentedOutBlock[]
  commented_out_lines: number
  commented_out_total: number
  suppressions: CommentSuppression[]
  suppression_counts: {
    kind: string
    count: number
    rules: [string, number][]
  }[]
  suppressions_total: number
  stale_refs: CommentItem[]
  stale_refs_total: number
  public: number
  documented: number
  undocumented: {
    name: string
    kind: string
    path: string
    line: number
    used_by: number
  }[]
  dirs: CommentDirStats[]
  without_tests: CommentTotals
  duration_ms: number
}

// ---- conflicts (/api/conflicts) ----

export interface ConflictWork {
  /** Worktree path, or `pr:<number>`. */
  id: string
  kind: "worktree" | "pull_request"
  branch: string | null
  label: string
  agent: string | null
  pr: number | null
  main: boolean
  active: boolean
  files: number
  mass_change: boolean
  /** The branch it merges into. */
  target: string
  /** Files where the target changed the same lines since this work started. */
  base_conflicts: string[]
  base_touched: number
  behind: number
}

export interface FileOverlap {
  path: string
  kind: "lines" | "added" | "rebase" | "file"
  /** [a first, a last, b first, b last] in the target's line numbers. */
  ranges: [number, number, number, number][]
}

export interface Overlap {
  a: string
  b: string
  risk: "high" | "low"
  files: FileOverlap[]
}

export interface Hotspot {
  path: string
  work: string[]
  kind:
    "lockfile" | "changelog" | "generated" | "registry" | "migration" | "file"
  advice: string
}

export interface ConflictReport {
  project: string
  pending?: boolean
  base: string | null
  work: ConflictWork[]
  overlaps: Overlap[]
  hotspots: Hotspot[]
  in_flight: Record<string, string[]>
  computed_at: number
  duration_ms: number
}

// ---- watches (/api/watches) ----

export type WatchEventKind =
  | "merged"
  | "closed"
  | "reopened"
  | "ci_failed"
  | "ci_passed"
  | "approved"
  | "changes_requested"
  | "conflict"
  | "base_moved"
  | "job_failed"
  | "job_succeeded"

export interface Watch {
  id: string
  project: string
  label: string | null
  pr: number | null
  branch: string | null
  worktree: string | null
  events: string[]
  wake: string | null
  node: string | null
  once: boolean
  created_at: number
  expires_at: number
  fired: number
  last_fired_at: number | null
}

export interface WatchEvent {
  seq: number
  at: number
  project: string
  kind: WatchEventKind
  title: string
  detail: string
  pr: number | null
  branch: string | null
  url: string | null
  involves: string[]
  watches: string[]
  jobs: string[]
}

export interface WatchesView {
  watches: Watch[]
  events: WatchEvent[]
  seq: number
  kinds: WatchEventKind[]
}

// ---- dead code (/api/deadcode) ----

export interface DeadSymbol {
  name: string
  kind: string
  path: string
  line: number
  end_line: number
  lines: number
  lang: string
  confidence: "high" | "medium"
}

export interface DeadFile {
  path: string
  lines: number
  symbols: number
}

export interface DeadDir {
  dir: string
  symbols: number
  lines: number
  files: number
}

export interface DeadCodeReport {
  project?: string
  symbols: DeadSymbol[]
  symbols_total: number
  symbol_lines: number
  files: DeadFile[]
  file_lines: number
  dirs: DeadDir[]
  checked_symbols: number
  duration_ms: number
}

// ---- context quality (/api/context-quality) ----

export interface QualitySnapshot {
  day: string
  at: number
  score: number
  tokens_max: number
  bytes_standing: number
  bytes_on_demand: number
  files: number
  rules: number
  enforced: number
  violations: number
  vague: number
  duplicate_bytes: number
  stale: number
  inconsistent: number
  coverage_gaps: number
}

export interface QualityPart {
  key: string
  label: string
  score: number
  weight: number
  value: string
  hint: string
}

export interface AgentContextSize {
  id: string
  name: string
  standing_bytes: number
  standing_tokens: number
  standing_files: [string, number][]
  on_demand_bytes: number
  on_demand_files: number
  scoped_bytes: number
  rules: number
  missing: number
}

export interface SizePoint {
  at: number
  commit: string
  subject: string
  standing_bytes: number
  total_bytes: number
  files: number
}

export interface ContextQuality {
  project: string
  now: QualitySnapshot
  parts: QualityPart[]
  agents: AgentContextSize[]
  detail: {
    vague: { text: string; sources: RuleRef[] }[]
    duplicates: { text: string; copies: number; sources: RuleRef[] }[]
    failing_checks: {
      id: string
      description: string
      source: string | null
      severity: string
      violations: number
    }[]
  }
  history: QualitySnapshot[]
  size_history: SizePoint[] | null
  size_history_pending: boolean
}

// ---- attention (/api/attention): counts for the home page and the sidebar ----

/** Each part is null while it's still being computed (cold hub) or isn't available. */
export interface Attention {
  project: string
  conflicts: {
    high: number
    low: number
    rebase: number
    hotspots: number
    work: number
    computed_at: number
  } | null
  worktrees: { total: number; active: number; dirty: number; merged: number }
  watches: { active: number; events_24h: number; last: WatchEvent | null }
  team: {
    peers: number
    online: number
    unread: number
    open_tasks: number
    leases: number
  } | null
  pulls: {
    open: number
    failing: number
    changes_requested: number
    approved: number
    runs_failed: number
    runs_running: number
    issues: number
  } | null
  context: {
    score: number
    stale: number
    inconsistent: number
    tokens: number
    violations: number
    day: string
  } | null
  deps: {
    vulnerable: number
    license_errors: number
    license_warnings: number
    deprecated: number
    outdated: number
  } | null
  dead_code: { symbols: number; files: number; lines: number } | null
  comments: {
    todo: number
    commented_out: number
    suppressions: number
    stale_refs: number
  } | null
}

/** `GET /api/conflicts?summary=true`: risk per piece of work that has any. */
export interface ConflictSummary {
  project: string
  pending?: boolean
  computed_at: number
  work: {
    id: string
    kind: "worktree" | "pull_request"
    pr: number | null
    branch: string | null
    /** Pairs with another piece of work changing the same lines. */
    high: number
    /** Pairs touching the same files in different places. */
    low: number
    /** Files its target changed on the same lines since it started. */
    rebase: number
  }[]
}

// ---- team ----

export interface TeamWork {
  repo: string
  project: string
  branch: string | null
  pr: number | null
  agent: string | null
  active: boolean
  ahead: number
  changed: number
  paths: string[]
  last_activity: number | null
}

export interface TeamPeer {
  id: string
  short: string
  user: string
  hub_name: string
  url: string
  online: boolean
  last_seen: number | null
  error: string | null
  trust_builds: boolean
  introduced_by: string | null
  work: TeamWork[]
}

export interface CacheStats {
  local_hits: number
  peer_hits: number
  misses: number
  puts: number
  refused: number
  bytes_from_peers: number
  by_peer: { user: string; hits: number; bytes: number }[]
  entries: number
  bytes: number
  parse_packs: {
    repo: string
    from: string
    parses: number
    bytes: number
    ms: number
    at: number
  }[]
}

export interface TeamOverview {
  me: {
    id: string
    short: string
    user: string
    hub_name: string
    url: string | null
    work: TeamWork[]
  }
  peers: TeamPeer[]
  settings: { share_paths: boolean; private_repos: string[] }
  version: number
  cache: CacheStats
}

export interface TeamActor {
  user: string
  agent: string | null
  branch: string | null
}

export interface TeamMessage {
  id: string
  n: number
  kind: "msg"
  at: number
  user: string
  mine: boolean
  from: TeamActor
  to: string | null
  re: string | null
  text: string
  unread: boolean
  repo: string | null
}

export interface TeamTask {
  id: string
  repo: string | null
  title: string
  text: string
  paths: string[]
  by: TeamActor
  by_user: string
  at: number
  status: "open" | "doing" | "blocked" | "done"
  claimed_by: TeamActor | null
  claimed_at: number | null
  lost_claims: TeamActor[]
  updated_at: number
  notes: { by: TeamActor; at: number; text: string; status: string | null }[]
  mine: boolean
}

export interface TeamLease {
  id: string
  repo: string | null
  paths: string[]
  by: TeamActor
  mine: boolean
  text: string
  at: number
  expires_at: number
}

export interface CoverageToolRun {
  tool: string
  unit: string
  status: "ran" | "missing" | "failed" | "skipped"
  exit: number | null
  ms: number
  detail?: string
}

export interface CoveragePoint {
  commit: string
  branch: string | null
  dirty: boolean
  scope: "full" | "affected"
  at: number
  lines: number
  covered: number
  pct: number
  files: number
  tools: string[]
}

export interface CoverageView {
  tracking: boolean
  running: boolean
  tools: {
    lang: string
    tool: string
    source: string
    installed: boolean
    install: string
    units: string[]
  }[]
  points: CoveragePoint[]
  latest: {
    commit: string
    branch: string | null
    scope: "full" | "affected"
    dirty: boolean
    at: number
    ms: number
    lines: number
    covered: number
    runs: CoverageToolRun[]
    files: { path: string; lines: number; covered: number }[]
  } | null
}

export interface CoveragePatch {
  running: boolean
  at: number
  tests: number
  ms: number
  runs: CoverageToolRun[]
  error?: string
  patch?: {
    base: string
    lines: number
    covered: number
    uncovered: [string, [number, number][]][]
    not_measured: string[]
    files: { path: string; before: number | null; now: number }[]
  }
}

export type SecretName = {
  name: string
  /** stage | shared | personal | cross | value | local */
  kind: string
  /** The source's secret name, or "local" / "policy". */
  from: string
  /** False when the policy withholds it from agents. */
  agents: boolean
}

export type SecretStage = {
  stage: string
  synced_at: number | null
  names: SecretName[]
  failed: string[]
  /** Agents may use this stage. */
  agents: boolean
}

export type SecretEvent = {
  at: number
  who: string
  action: string
  stage: string
  detail: string
  names: number
  allowed: boolean
}

/** Reviewed: { Reviewed: "origin/main" } | "Trusted" | "Working" */
export type SecretPolicyFrom = { Reviewed: string } | "Trusted" | "Working"

export type SecretsView =
  | {
      configured: false
      keystore: string
      /** Stages another checkout of this repo synced; agents can't use them here. */
      stored?: SecretStage[]
    }
  | {
      configured: true
      policy: SecretPolicyFrom
      agent_policy: SecretPolicyFrom | null
      agent_policy_error: string | null
      source: { kind: string; region?: string; profile?: string }
      default_stage: string
      stages: SecretStage[]
      agents: { stages: string[]; deny: string[]; commands: string[] }
      apps: string[]
      keystore: string
      audit: SecretEvent[]
    }

/** A local service's state (`.gittem/services.yaml`, run by the hub). */
export interface LocalServiceStatus {
  name: string
  checkout: string
  state:
    | "stopped"
    | "starting"
    | "running"
    | "ready"
    | "stopping"
    | "restarting"
    | "exited"
    | "failed"
  pid: number | null
  started_at: number | null
  ready_at: number | null
  ended_at: number | null
  exit_code: number | null
  /** Who started it: an agent's name; null: a person. */
  agent: string | null
  stage: string | null
  port: number | null
  log_lines: number
  /** Times it was started again after ending on its own, in the current run of crashes. */
  restarts?: number
}

export interface LocalServiceDef {
  run: string
  cwd?: string
  stage?: string
  port?: number
  env?: Record<string, string>
  depends_on?: string[]
  description?: string
  restart?: "on-failure" | "always" | "no"
}

export interface LocalServicesView {
  checkout: string
  file: string
  configured: boolean
  error: string | null
  services: {
    name: string
    def: LocalServiceDef
    status: LocalServiceStatus
  }[]
  /** Running in the project's other checkouts. */
  elsewhere: LocalServiceStatus[]
}

export interface LocalServiceLine {
  seq: number
  at: number
  stream: "stdout" | "stderr" | "system"
  text: string
}

/** A setup step that ran while making or setting up a worktree. */
export interface WorktreeStepRun {
  name: string
  ok: boolean
  ms: number
  why: string
  tail?: string
}

export interface WorktreeCreated {
  path: string
  branch: string
  /** copy (from the template), checkout (plain git worktree add) or adopted */
  how: string
  ms: number
  steps: WorktreeStepRun[]
  port_offset: number
  notes: string[]
  phases: [string, number][]
}

export interface WorktreeRemoved {
  path: string
  trash: string | null
  branch_deleted: boolean
  notes: string[]
}

export interface WorktreeTrashEntry {
  id: string
  path: string
  branch: string | null
  head: string
  removed: number
  changed: number
}

export interface WorktreeTemplate {
  generation: number
  root: string
  commit: string
  base: string
  built: number
  ms: number
  hashes: Record<string, string>
  steps: WorktreeStepRun[]
  how: string
}

export interface WorktreeLifecycle {
  project: string
  template: WorktreeTemplate | null
  trash: WorktreeTrashEntry[]
  steps: { name: string; run: string; dir: string }[]
  config_from: string
  root: string
  worktrees: {
    path: string
    port_offset: number
    by: string | null
    how: string | null
    created: number | null
    ms: number | null
  }[]
  integrations: { tool: string; on: boolean; file: string }[]
}

/** `GET /api/ci/report`: where the time goes between push and merge. */
export interface CiReport {
  repo: string
  since: string
  prs: number
  runs_read: number
  truncated: boolean
  unread: number
  wait_median_s: number
  wait_p90_s: number
  wait_total_s: number
  runs_per_pr_median: number
  prs_with_failure: number
  passed_on_rerun: number
  merged_while_running: number
  merged_while_red: number
  base_moves_median: number
  prs_updated_from_base: number
  runs_after_base_updates: number
  by_author: {
    author: string
    kind: string
    prs: number
    wait_median_s: number
    runs: number
    prs_with_failure: number
  }[]
  pulls: {
    number: number
    title: string
    author: string
    url: string
    wait_s: number
    open_s: number
    runs: number
    failed_runs: number
    reruns: number
    merged_while_running: boolean
    merged_while_red: boolean
    base_moves: number
    base_updates: number
  }[]
  workflows: {
    workflow: string
    runs: number
    failed: number
    duration_median_s: number
    passed_on_rerun: number
  }[]
  slowest: {
    workflow: string
    url: string
    duration_s: number
    job: string
    job_s: number
    job_setup_s: number
    path: string[]
  }[]
}

export interface CiJobTimes {
  name: string
  conclusion: string
  queued_s: number
  total_s: number
  setup_s: number
  test_s: number
  other_s: number
  on_path: boolean
}

export interface CiShardGroup {
  group: string
  shards: [string, number][]
  slowest: string
  max_s: number
  mean_s: number
  setup_mean_s: number
  balanced_s: number
  saving_s: number
  /** A shard whose setup took far longer than the others': job, its setup, the median setup. */
  slow_setup?: [string, number, number]
}

export interface CiRunTimes {
  id: number
  workflow: string
  url: string
  duration_s: number
  path: string[]
  jobs: CiJobTimes[]
  shards: CiShardGroup[]
}

export interface CiEscapeSuspect {
  number: number
  title: string
  author: string
  url: string
  reason:
    "not_run" | "stale" | "job_not_run" | "merged_red" | "merge_skew" | "passed"
  why: string
  verified?: string
}

export interface CiEscapes {
  repo: string
  base: string
  since: string
  days: number
  push_runs: number
  failed_push_runs: number
  breaks: number
  escapes: {
    workflow: string
    run: number
    url: string
    sha: string
    at: string
    jobs: string[]
    tests: string[]
    reason: string
    suspects: CiEscapeSuspect[]
    fixed?: string
    fixed_after_s?: number
  }[]
  reasons: [string, number][]
  truncated: boolean
}

export interface CiTimes {
  repo: string
  days: number
  runs: CiRunTimes[]
  trends: {
    workflow: string
    group: string
    runs: number
    uneven: number
    saving_median_s: number
    slowest: [string, number]
    slow_setup: number
    example: string
  }[]
}
