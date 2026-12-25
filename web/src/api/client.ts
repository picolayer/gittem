import { getToken } from "./token"
import type {
  BuildCaches,
  InboxAction,
  InboxItem,
  AgentMode,
  AgentRun,
  WorktreeAgents,
  WorktreeCreated,
  WorktreeLifecycle,
  WorktreeRemoved,
  WorktreeSnapshot,
  WorktreeBack,
  WorktreeTemplate,
  CoverageView,
  SecretRequest,
  SecretsView,
  CoveragePatch,
  TeamOverview,
  TeamMessage,
  TeamTask,
  TeamLease,
  CheckReport,
  ContractsReport,
  Generator,
  KnownViolations,
  CodeFile,
  CodeFileInfo,
  CodeGraph,
  CodeSummary,
  CodeSymbol,
  CreateJobRequest,
  HubInfo,
  DepsInventory,
  DesignGuide,
  DesignSystem,
  DepsPackage,
  Job,
  SkippedJob,
  JobLogLine,
  McpKeysView,
  McpReport,
  Node,
  Project,
  RulesReport,
  SymbolDetail,
  Topology,
  ForgeView,
  SimilarView,
  GithubUsage,
  CiReport,
  CiCheck,
  CiEscapes,
  CiTimes,
  ModuleGraph,
  Worktree,
  CommentsReport,
  ConflictReport,
  ContextQuality,
  DeadCodeReport,
  Watch,
  WatchesView,
  Attention,
  ConflictSummary,
  LocalServiceLine,
  LocalServiceStatus,
  LocalServicesView,
  EffectsView,
  ExtensionLogEntry,
  ExtensionsView,
  ResourcesView,
  SettingsFiles,
  HubMemory,
  ReadyView,
  DiagnosticsState,
  FailuresView,
  NoteCheck,
  NotePlaces,
  FeedbackIssue,
  FeedbackReport,
  FeedbackView,
  NotesView,
  LedgerEntry,
  Toolchain,
  WhyView,
  DocsCheck,
  ChangeImpact,
  CiFlaky,
  Quarantined,
  ChangelogView,
} from "./types"

export class ApiError extends Error {
  status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

type Listener = () => void
let onUnauthorized: Listener = () => {}
let onNetworkError: Listener = () => {}

export function setApiHandlers(h: {
  unauthorized: Listener
  networkError: Listener
}) {
  onUnauthorized = h.unauthorized
  onNetworkError = h.networkError
}

/** Set while `withSignal` starts a read, for the requests it makes. */
let readSignal: AbortSignal | undefined

/** Start a read whose requests end when `signal` aborts, without each API method taking one. */
export function withSignal<T>(
  signal: AbortSignal,
  read: () => Promise<T>
): Promise<T> {
  readSignal = signal
  try {
    return read()
  } finally {
    readSignal = undefined
  }
}

export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const signal = init?.signal ?? readSignal
  const token = getToken()
  // The caller's headers win over these defaults.
  const headers = new Headers(init?.headers)
  if (token && !headers.has("Authorization"))
    headers.set("Authorization", `Bearer ${token}`)
  if (init?.body && !headers.has("Content-Type"))
    headers.set("Content-Type", "application/json")
  let res: Response
  try {
    res = await fetch(path, { ...init, headers, signal })
  } catch (e) {
    // Nobody waits for it any more: not a sign that the hub is down.
    if (signal?.aborted) throw e
    onNetworkError()
    throw new ApiError(0, "The hub is unreachable")
  }
  if (res.status === 401) {
    onUnauthorized()
    throw new ApiError(401, "Unauthorized")
  }
  if (!res.ok) {
    let message = res.statusText
    try {
      const body = (await res.json()) as { error?: string }
      if (body.error) message = body.error
    } catch {
      /* not JSON */
    }
    throw new ApiError(res.status, message)
  }
  return (await res.json()) as T
}

const q = (v: string) => encodeURIComponent(v)

/**
 * The project code requests target. The store sets it; `null` means the hub's default project,
 * which keeps the API calls identical to hubs older than projects.
 */
let currentProject: string | null = null
export function setApiProject(id: string | null) {
  currentProject = id
}
/** Appends `project=` to a path when a project is selected. */
function scoped(path: string, project = currentProject): string {
  if (!project) return path
  return `${path}${path.includes("?") ? "&" : "?"}project=${q(project)}`
}

export const api = {
  hub: () => request<HubInfo>("/api/hub"),
  nodes: () => request<Node[]>("/api/nodes"),
  removeNode: (id: string) =>
    request<Node>(`/api/nodes/${q(id)}`, { method: "DELETE" }),
  jobs: () => request<Job[]>("/api/jobs"),
  job: (id: string) =>
    request<{ job: Job; logs: JobLogLine[] }>(`/api/jobs/${q(id)}`),
  createJob: (body: CreateJobRequest) =>
    request<Job | SkippedJob>("/api/jobs", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deps: (rescan = false) =>
    request<DepsInventory>(scoped(`/api/deps${rescan ? "?rescan=true" : ""}`)),
  depsPackage: (purl: string) =>
    request<DepsPackage>(scoped(`/api/deps/package?purl=${q(purl)}`)),
  /** The SBOM as text (fetched with auth, then saved by the caller). */
  depsSbom: async (format: "cyclonedx" | "spdx") => {
    const token = getToken()
    const res = await fetch(scoped(`/api/deps/sbom?format=${format}`), {
      headers: token ? { Authorization: `Bearer ${token}` } : {},
    })
    if (!res.ok) throw new Error(`SBOM: HTTP ${res.status}`)
    const name =
      /filename="([^"]+)"/.exec(
        res.headers.get("content-disposition") ?? ""
      )?.[1] ?? `sbom.${format}.json`
    return { name, blob: await res.blob() }
  },
  cancelJob: (id: string) =>
    request<Job>(`/api/jobs/${q(id)}/cancel`, { method: "POST" }),
  codeSummary: () => request<CodeSummary>(scoped("/api/code/summary")),
  codeFiles: (tests = true) =>
    request<CodeFileInfo[]>(scoped(`/api/code/files?tests=${tests}`)),
  codeFile: (path: string) =>
    request<CodeFile>(scoped(`/api/code/file?path=${q(path)}`)),
  symbols: (query: string, limit = 50, tests = true) =>
    request<CodeSymbol[]>(
      scoped(`/api/code/symbols?q=${q(query)}&limit=${limit}&tests=${tests}`)
    ),
  symbol: (id: string) =>
    request<SymbolDetail>(scoped(`/api/code/symbols/${q(id)}`)),
  graph: () => request<CodeGraph>(scoped("/api/code/graph")),
  moduleGraph: (dir: string, tests = true) =>
    request<ModuleGraph>(
      scoped(`/api/code/graph?dir=${q(dir)}&tests=${tests}`)
    ),
  reindex: () =>
    request<CodeSummary>(scoped("/api/code/reindex"), { method: "POST" }),
  design: () => request<DesignSystem>(scoped("/api/design")),
  services: () => request<Topology>(scoped("/api/services")),
  /** Of `checkout`, a worktree's folder, or of the project's own. */
  localServices: (checkout?: string) =>
    request<LocalServicesView>(
      scoped(`/api/local-services${checkout ? `?path=${q(checkout)}` : ""}`)
    ),
  worktreeLifecycle: () =>
    request<WorktreeLifecycle>(scoped("/api/worktrees/lifecycle")),
  createWorktree: (body: { branch: string; base?: string }) =>
    request<WorktreeCreated>("/api/worktrees", {
      method: "POST",
      body: JSON.stringify({ ...body, project: currentProject ?? undefined }),
    }),
  /** Run the project's worktree setup (copy env files, install, …) again in `path`. */
  setupWorktree: (path: string) =>
    request<WorktreeCreated>("/api/worktrees/setup", {
      method: "POST",
      body: JSON.stringify({ path }),
    }),
  worktreeAgents: () => request<WorktreeAgents>("/api/worktrees/agents"),
  /** `continue` goes on with the session of the last run in `path`. */
  startWorktreeAgent: (body: {
    path: string
    agent: string
    mode: AgentMode
    task: string
    continue?: boolean
  }) =>
    request<AgentRun>("/api/worktrees/agents", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  stopWorktreeAgent: (path: string) =>
    request<{ stopped: boolean }>("/api/worktrees/agents/stop", {
      method: "POST",
      body: JSON.stringify({ path }),
    }),
  worktreeAgentLogs: (path: string, since: number, wait: number) =>
    request<{ lines: LocalServiceLine[]; seq: number; run: number }>(
      `/api/worktrees/agents/logs?path=${q(path)}&since=${since}&wait=${wait}&last=3000`
    ),
  /** Stop the services gittem started in `path`. */
  stopWorktreeServices: (path: string) =>
    request<{ stopped: unknown[] }>("/api/worktrees/stop-services", {
      method: "POST",
      body: JSON.stringify({ path }),
    }),
  removeWorktree: (body: {
    path: string
    force?: boolean
    delete_branch?: boolean
  }) =>
    request<WorktreeRemoved>("/api/worktrees/remove", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  restoreWorktree: (id: string) =>
    request<{ path: string; notes: string[] }>("/api/worktrees/restore", {
      method: "POST",
      body: JSON.stringify({ id, project: currentProject ?? undefined }),
    }),
  worktreeSnapshots: (path: string) =>
    request<WorktreeSnapshot[]>(`/api/worktrees/snapshots?path=${q(path)}`),
  worktreeBack: (body: { path: string; id: string; files?: string[] }) =>
    request<WorktreeBack>("/api/worktrees/back", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  buildWorktreeTemplate: () =>
    request<WorktreeTemplate>(scoped("/api/worktrees/template"), {
      method: "POST",
    }),
  localServiceAction: (
    name: string,
    action: "start" | "stop" | "restart",
    checkout?: string
  ) =>
    request<LocalServiceStatus>(
      scoped(
        `/api/local-services/${q(name)}/${action}${checkout ? `?path=${q(checkout)}` : ""}`
      ),
      { method: "POST" }
    ),
  localServiceLogs: (
    name: string,
    since: number,
    wait: number,
    checkout: string
  ) =>
    request<{
      lines: LocalServiceLine[]
      seq: number
      run: number
      status: LocalServiceStatus | null
    }>(
      scoped(
        `/api/local-services/${q(name)}/logs?path=${q(checkout)}&${since ? `since=${since}&wait=${wait}&last=3000` : "last=500"}`
      )
    ),
  worktrees: () =>
    request<{ project: string; worktrees: Worktree[]; active: number }>(
      scoped("/api/worktrees")
    ),
  github: () => request<GithubUsage>("/api/github"),
  /** Starts making an app for the project's owner: the page that takes the browser to GitHub. */
  githubAppNew: (extra: boolean) =>
    request<{ owner: string; url: string }>("/api/github/apps", {
      method: "POST",
      body: JSON.stringify({
        project: currentProject,
        origin: window.location.origin,
        extra,
      }),
    }),
  githubAppRemove: (id: number) =>
    request<{ removed: { id: number } }>(`/api/github/apps/${id}`, {
      method: "DELETE",
    }),
  similar: (body: { number?: number; title?: string }) =>
    request<SimilarView>("/api/similar", {
      method: "POST",
      body: JSON.stringify({ ...body, project: currentProject }),
    }),
  forge: (refresh = false) =>
    request<ForgeView>(scoped(`/api/forge${refresh ? "?refresh=true" : ""}`)),
  designGuide: (app?: string) =>
    request<DesignGuide>(
      scoped(`/api/design/guide${app !== undefined ? `?app=${q(app)}` : ""}`)
    ),
  writeDesignGuide: () =>
    request<{ path: string }>(scoped("/api/design/guide"), { method: "POST" }),
  startPreview: (app: string) =>
    request<{ url: string; startup_ms?: number }>(
      scoped(`/api/design/preview?app=${q(app)}`),
      { method: "POST" }
    ),
  stopPreview: (app: string) =>
    request<{ stopped: boolean }>(scoped(`/api/design/preview?app=${q(app)}`), {
      method: "DELETE",
    }),
  projects: () =>
    request<{ default: string | null; projects: Project[] }>("/api/projects"),
  addProject: (body: { path: string; name?: string }) =>
    request<Project>("/api/projects", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  removeProject: (id: string) =>
    request<Project>(`/api/projects/${q(id)}`, { method: "DELETE" }),
  reindexProject: (id: string) =>
    request<Project>(`/api/projects/${q(id)}/reindex`, { method: "POST" }),
  conflicts: (project?: string | null) =>
    request<ConflictReport>(
      scoped("/api/conflicts", project ?? currentProject)
    ),
  conflictSummary: (project?: string | null) =>
    request<ConflictSummary>(
      scoped("/api/conflicts", project ?? currentProject) +
        (scoped("/api/conflicts", project ?? currentProject).includes("?")
          ? "&"
          : "?") +
        "summary=true"
    ),
  secrets: (project?: string | null) =>
    request<SecretsView>(scoped("/api/secrets", project ?? currentProject)),
  syncSecrets: (stage: string, project?: string | null) => {
    const url = scoped("/api/secrets/sync", project ?? currentProject)
    return request<
      { stage: string; synced: number; failed: string[]; ms: number }[]
    >(`${url}${url.includes("?") ? "&" : "?"}stage=${q(stage)}`, {
      method: "POST",
    })
  },
  secretRequests: () => request<SecretRequest[]>("/api/secrets/approvals"),
  answerSecretRequest: (id: string, project: string, approve: boolean) =>
    request<{ ok: boolean }>(`/api/secrets/approvals/${q(id)}`, {
      method: "POST",
      body: JSON.stringify({ project, approve }),
    }),
  ciCheck: (project?: string | null) =>
    request<{ check: CiCheck; text: string }>(
      scoped("/api/ci/check", project ?? currentProject)
    ),
  ciEscapes: (days: number, project?: string | null) =>
    request<{ escapes: CiEscapes; text: string }>(
      scoped(`/api/ci/escapes?days=${days}`, project ?? currentProject)
    ),
  ciTimes: (days: number, project?: string | null) =>
    request<{ times: CiTimes; text: string }>(
      scoped(`/api/ci/times?days=${days}`, project ?? currentProject)
    ),
  ciFlaky: (days: number, project?: string | null) =>
    request<{ flaky: CiFlaky; text: string }>(
      scoped(`/api/ci/flaky?days=${days}`, project ?? currentProject)
    ),
  quarantined: (project?: string | null) =>
    request<Quarantined>(
      scoped("/api/ci/quarantined", project ?? currentProject)
    ),
  ciReport: (days: number, project?: string | null) =>
    request<{ report: CiReport; text: string }>(
      scoped(`/api/ci/report?days=${days}`, project ?? currentProject)
    ),
  coverage: (project?: string | null) =>
    request<CoverageView>(scoped("/api/coverage", project ?? currentProject)),
  runCoverage: (project?: string | null) =>
    request<{ started: boolean }>(
      scoped("/api/coverage/run", project ?? currentProject),
      { method: "POST" }
    ),
  coveragePatch: (path: string, wait = 0) =>
    request<CoveragePatch>(`/api/coverage/patch?path=${q(path)}&wait=${wait}`),
  deadcode: (project?: string | null) =>
    request<DeadCodeReport>(scoped("/api/deadcode", project ?? currentProject)),
  contextQuality: (project?: string | null) =>
    request<ContextQuality>(
      scoped("/api/context-quality", project ?? currentProject)
    ),
  attention: (project?: string | null) =>
    request<Attention>(scoped("/api/attention", project ?? currentProject)),
  watches: (project?: string | null) =>
    request<WatchesView>(scoped("/api/watches", project ?? currentProject)),
  addWatch: (body: {
    project?: string | null
    pr?: number
    branch?: string
    worktree?: string
    events?: string[]
    wake?: string
    hours?: number
    once?: boolean
    label?: string
  }) =>
    request<Watch>("/api/watches", {
      method: "POST",
      body: JSON.stringify({
        ...body,
        project: body.project ?? currentProject,
      }),
    }),
  team: () => request<TeamOverview>("/api/team"),
  teamInvite: () =>
    request<{ invite: string; expires_at: number; url: string }>(
      "/api/team/invite",
      { method: "POST" }
    ),
  teamJoin: (invite: string) =>
    request<{ joined: string; hub: string; introduced_to: number }>(
      "/api/team/join",
      { method: "POST", body: JSON.stringify({ invite }) }
    ),
  teamTrust: (id: string, trust_builds: boolean) =>
    request<{ ok: boolean }>(`/api/team/peers/${q(id)}`, {
      method: "PATCH",
      body: JSON.stringify({ trust_builds }),
    }),
  teamRemove: (id: string) =>
    request<{ removed: boolean }>(`/api/team/peers/${q(id)}`, {
      method: "DELETE",
    }),
  teamSettings: (s: { share_paths: boolean; private_repos: string[] }) =>
    request<{ ok: boolean }>("/api/team/settings", {
      method: "POST",
      body: JSON.stringify(s),
    }),
  teamPost: (body: {
    kind: "msg" | "task" | "claim" | "update" | "lease" | "release"
    to?: string
    re?: string
    title?: string
    text?: string
    status?: string
    paths?: string[]
    minutes?: number
  }) =>
    request<{ id: string }>("/api/team/events", {
      method: "POST",
      body: JSON.stringify({ ...body, project: currentProject, agent: null }),
    }),
  teamMessages: () =>
    request<{ messages: TeamMessage[]; unread: number; next: number }>(
      scoped("/api/team/messages?limit=300", currentProject)
    ),
  teamRead: (upto: number) =>
    request<{ ok: boolean }>("/api/team/read", {
      method: "POST",
      body: JSON.stringify({ reader: "me", upto }),
    }),
  teamBoard: () =>
    request<{ tasks: TeamTask[]; leases: TeamLease[] }>(
      scoped("/api/team/board", currentProject)
    ),
  /** Uses of a name in other in-flight work and on the target since `path` branched. */
  elsewhere: (name: string, path: string) =>
    request<{ uses: { where: string; at: string }[] }>(
      scoped(`/api/code/elsewhere?name=${q(name)}&path=${q(path)}`)
    ),
  /** The next release's entries, and whether the checkout at `path` (or the project) has its own. */
  changelog: (path?: string) =>
    request<ChangelogView>(
      path ? `/api/changelog?path=${q(path)}` : scoped("/api/changelog")
    ),
  /** Why a pull request's CI failed: its newest failed run's jobs, tests and log lines. */
  ciFailure: (pr: number) =>
    request<{ text: string; error?: string | null }>(
      scoped(`/api/ci/failure?pr=${pr}`)
    ),
  /** Why code is like it is: `anchor` is a folder, file, `path#Symbol` or `path:LINE`. */
  why: (anchor: string) =>
    request<WhyView>(scoped(`/api/why?anchor=${q(anchor)}`)),
  /** What the project checkout's uncommitted and branch change reaches, and its tests. */
  changeImpact: () => request<ChangeImpact>(scoped("/api/code/changes")),
  /** The same, with the deployables it ships in: slower on a large repository, so asked apart. */
  changeDeploys: () =>
    request<ChangeImpact>(scoped("/api/code/changes?deploys=true")),
  docsCheck: () => request<DocsCheck>(scoped("/api/docs/check")),
  notes: () => request<NotesView>(scoped("/api/notes")),
  addNote: (body: { anchor: string; kind: string; text: string }) =>
    request<{ file: string }>("/api/notes", {
      method: "POST",
      body: JSON.stringify({ ...body, project: currentProject ?? undefined }),
    }),
  /** Where a note would apply; writes nothing. */
  previewNote: (anchor: string) =>
    request<{ anchor: string; places: NotePlaces | null }>("/api/notes", {
      method: "POST",
      body: JSON.stringify({
        anchor,
        dry_run: true,
        project: currentProject ?? undefined,
      }),
    }),
  /** The check that would enforce a note; `write` adds it to the checks, turned off. */
  noteCheck: (id: string, write: boolean) =>
    request<NoteCheck>("/api/notes/check", {
      method: "POST",
      body: JSON.stringify({ id, write, project: currentProject ?? undefined }),
    }),
  ledger: (limit = 300) =>
    request<{ entries: LedgerEntry[] }>(`/api/context/ledger?limit=${limit}`),
  toolchain: () => request<Toolchain>(scoped("/api/tools")),
  /** Every checkout's last type and lint check, without starting one. */
  diagnostics: () => request<DiagnosticsState[]>("/api/diagnostics"),
  /** Checks one checkout now when its edits are newer than the last check. */
  checkCheckout: (path: string) =>
    request<DiagnosticsState>(`/api/diagnostics?path=${q(path)}&wait=0`),
  failures: (path: string) =>
    request<FailuresView>(`/api/failures?path=${q(path)}`),
  baseImpact: (cwd: string) =>
    request<{ impact: unknown; text: string }>(
      `/api/base-impact?cwd=${q(cwd)}`
    ),
  verified: (cwd: string) =>
    request<{
      record: { ok: boolean; started: string; secs: number; selection: string }
      valid: boolean
      signer: string
      text: string
    }>(`/api/verified?cwd=${q(cwd)}`),
  /** Asks GitHub: several calls, so only on demand. */
  ready: (pr: number) => request<ReadyView>(scoped(`/api/ready?pr=${pr}`)),
  effects: (opts: { all?: boolean; limit?: number } = {}) =>
    request<EffectsView>(
      scoped(
        `/api/effects?limit=${opts.limit ?? 200}${opts.all ? "&all=true" : ""}`
      )
    ),
  /** Marks one handled; a watch is removed and a job cancelled. */
  effectDone: (id: string) =>
    request<{ closed: string; text: string }>(`/api/effects/${q(id)}/done`, {
      method: "POST",
    }),
  /** Items of every state and project: closed ones are few. */
  inbox: () => request<{ items: InboxItem[] }>("/api/inbox?state=all"),
  inboxAct: (ids: string[], action: InboxAction, until?: number) =>
    request<{ items: InboxItem[] }>("/api/inbox", {
      method: "POST",
      body: JSON.stringify({ ids, action, until }),
    }),
  /** Reports of every state and project, and what was said of each kind of context. */
  feedback: () => request<FeedbackView>("/api/feedback?state=all"),
  feedbackDone: (ids: string[], done: boolean) =>
    request<{ reports: FeedbackReport[] }>("/api/feedback/done", {
      method: "POST",
      body: JSON.stringify({ ids, done }),
    }),
  feedbackIssue: (id: string) =>
    request<FeedbackIssue>(`/api/feedback/${q(id)}/issue`),
  extensions: () => request<ExtensionsView>(scoped("/api/extensions")),
  /** The newest first. */
  extensionLog: () =>
    request<ExtensionLogEntry[]>(scoped("/api/extensions/log?last=100")),
  /** `hash`: the version the person looked at. The hub refuses another one. */
  trustExtension: (id: string, hash: string) =>
    request<{ ok: boolean }>(scoped(`/api/extensions/${q(id)}/trust`), {
      method: "POST",
      body: JSON.stringify({ hash }),
    }),
  untrustExtension: (id: string) =>
    request<{ ok: boolean }>(scoped(`/api/extensions/${q(id)}/trust`), {
      method: "DELETE",
    }),
  resources: () => request<ResourcesView>("/api/resources"),
  settingsFiles: () => request<SettingsFiles>(scoped("/api/config")),
  memory: () => request<HubMemory>("/api/memory"),
  setMemory: (memory: string) =>
    request<HubMemory>("/api/memory", {
      method: "PUT",
      body: JSON.stringify({ memory }),
    }),
  /** A person starts or stops one; gittem stops what it started when no session uses it. */
  resourceAction: (name: string, action: "start" | "stop") =>
    request<{ text: string }>(`/api/resources/${q(name)}/${action}`, {
      method: "POST",
    }),
  buildCaches: () =>
    request<BuildCaches>(scoped("/api/cache/builds", currentProject)),
  /** For the person, in every repository; a repository can still refuse. */
  switchBuildCache: (tool: string, on: boolean) =>
    request<{ text: string }>(scoped("/api/cache/builds", currentProject), {
      method: "POST",
      body: JSON.stringify({ tool, on }),
    }),
  removeWatch: (id: string) =>
    request<{ removed: string }>(`/api/watches/${q(id)}`, { method: "DELETE" }),
  comments: (project?: string | null) =>
    request<CommentsReport>(scoped("/api/comments", project ?? currentProject)),
  rules: (project?: string | null) =>
    request<RulesReport>(scoped("/api/rules", project ?? currentProject)),
  mcp: (project?: string | null) =>
    request<McpReport>(scoped("/api/mcp", project ?? currentProject)),
  mcpKeys: () => request<McpKeysView>("/api/mcp-keys"),
  revokeMcpKey: (id: string) =>
    request<{ ok: boolean }>(`/api/mcp-keys/${q(id)}`, { method: "DELETE" }),
  knownViolations: (project?: string | null) =>
    request<{ known: KnownViolations[] }>(
      scoped("/api/checks/known", project ?? currentProject)
    ),
  contracts: (project?: string | null) =>
    request<ContractsReport>(
      scoped("/api/contracts", project ?? currentProject)
    ),
  generators: (project?: string | null) =>
    request<{ generators: Generator[]; error: string | null }>(
      scoped("/api/generators", project ?? currentProject)
    ),
  checks: (opts: {
    project?: string | null
    mode: "tree" | "change"
    base?: string
  }) =>
    request<CheckReport>(
      scoped(
        `/api/checks?mode=${opts.mode}${opts.base ? `&base=${q(opts.base)}` : ""}`,
        opts.project ?? currentProject
      )
    ),
}
