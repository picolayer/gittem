import { create } from "zustand"

import { errorText } from "@/lib/errors"
import { notifies, onNotifies } from "@/lib/notify"

import { api, ApiError, setApiHandlers, setApiProject } from "./client"
import { openEventStream } from "./events"
import { clearToken, setToken } from "./token"
import type {
  CodeSummary,
  HubInfo,
  Job,
  JobLogLine,
  Node,
  Project,
  Worktree,
} from "./types"

export type AuthState = "checking" | "ok" | "needs-token"
/** Counters the GUI watches to know when to reload something. */
type Version =
  | "checksVersion"
  | "depsVersion"
  | "coverageVersion"
  | "conflictsVersion"
  | "worktreeLifecycleVersion"
  | "localServicesVersion"
  | "resourcesVersion"
  | "extensionsVersion"
  | "secretsVersion"
  | "settingsVersion"
  | "approvalsVersion"
  | "inboxVersion"
  | "feedbackVersion"
  | "mcpKeysVersion"
  | "watchVersion"
  | "teamVersion"
  | "effectsVersion"
export type Connection = "connecting" | "live" | "down"

const MAX_LOG_LINES = 5000
/** How long a tab is hidden before it closes its event stream. */
const HIDDEN_MS = 10_000
const PROJECT_KEY = "gittem.project"

/** `?project=` on first load picks the project (and is removed from the URL), else the last one used. */
function initProject(): string | null {
  const url = new URL(window.location.href)
  const fromUrl = url.searchParams.get("project")
  if (fromUrl) {
    localStorage.setItem(PROJECT_KEY, fromUrl)
    url.searchParams.delete("project")
    window.history.replaceState(
      window.history.state,
      "",
      url.pathname + url.search + url.hash
    )
    return fromUrl
  }
  return localStorage.getItem(PROJECT_KEY)
}

interface State {
  auth: AuthState
  connection: Connection
  hub: HubInfo | null
  nodes: Record<string, Node>
  /** The hub has said which nodes there are. */
  nodesLoaded: boolean
  jobs: Record<string, Job>
  logs: Record<string, JobLogLine[]>
  code: CodeSummary | null
  codeVersion: number
  /** Bumped when the hub re-runs the current project's enforced rules (`checks` event). */
  checksVersion: number
  /** Bumped when the hub finishes a dependency lookup for the current project. */
  depsVersion: number
  /** Bumped when the current project's conflict report is recomputed. */
  conflictsVersion: number
  /** Bumped when a coverage run of the current project finishes. */
  coverageVersion: number
  /** Bumped on watch events and watch changes in the current project. */
  watchVersion: number
  teamVersion: number
  /** Bumped when the event stream opens again: events were missed, so pages reload. */
  reconnectVersion: number
  /** Bumped when an agent leaves something outside a repository, or it's undone or handled. */
  effectsVersion: number
  /** Bumped when a local service starts, becomes ready, stops or exits. */
  localServicesVersion: number
  resourcesVersion: number
  extensionsVersion: number
  /** Bumped when somebody used the current project's secrets, or changed them. */
  secretsVersion: number
  /** Bumped when the current project's settings change (`gittem.toml`, `.gittem/`), or yours. */
  settingsVersion: number
  /** Bumped when an agent asks to use a secret, or a request is answered or ends. */
  approvalsVersion: number
  /** Bumped when what needs the person changes. */
  inboxVersion: number
  /** Bumped when something is reported about gittem, or a report is marked done. */
  feedbackVersion: number
  mcpKeysVersion: number
  /** Bumped when a worktree is made, removed or restored through gittem, or the template changes. */
  worktreeLifecycleVersion: number
  lastEventAt: number | null
  projects: Record<string, Project>
  /** The hub's default project (`--repo`, else the first one). */
  defaultProject: string | null
  /** The project the user picked; null or unknown means the default project. */
  selectedProject: string | null
  /** The current project's git worktrees by path, kept live by `worktree` events. */
  worktrees: Record<string, Worktree>
  /** Whether the current project's have been read, and why not when that failed. */
  worktreesRead: boolean
  worktreesError: string | null
  /** How many of them something is writing to right now. */
  activeWorktrees: number
}

interface Actions {
  start: () => void
  submitToken: (token: string) => Promise<boolean>
  signOut: () => void
  refresh: () => Promise<void>
  loadWorktrees: () => void
  /** Reads a job and its output so far. */
  loadJob: (id: string) => Promise<void>
  /** Keeps a job's output while its page is open. Returns what to call when it closes. */
  followLog: (id: string) => () => void
  upsertJob: (job: Job) => void
  setCode: (s: CodeSummary) => void
  setProject: (id: string | null) => void
  upsertProject: (p: Project) => void
  setProjects: (list: Project[], def: string | null) => void
}

/** The project the GUI shows: the selected one if it still exists, else the hub's default. */
export function currentProjectId(
  s: Pick<State, "projects" | "selectedProject" | "defaultProject">
): string | null {
  if (s.selectedProject && s.projects[s.selectedProject])
    return s.selectedProject
  return s.defaultProject
}

/**
 * Whether there is a project to ask the hub about. `loading`: the hub hasn't said which it has.
 * `none`: it has none. `error`: it can't read the current one, as when its folder was moved.
 */
export type ProjectState = "loading" | "none" | "error" | "ok"

export function projectState(
  s: Pick<
    State,
    "hub" | "connection" | "projects" | "selectedProject" | "defaultProject"
  >
): ProjectState {
  // A hub that can't be reached: ask, so that pages say so.
  if (!s.hub) return s.connection === "down" ? "ok" : "loading"
  // Older than projects: it has one repository.
  if (s.hub.projects === undefined) return "ok"
  const p = s.projects[currentProjectId(s) ?? ""]
  if (!p) return "none"
  return p.status === "error" ? "error" : "ok"
}

export const useHub = create<State & Actions>()((set, get) => {
  let es: { close: () => void } | null = null
  let retryTimer: number | undefined
  let started = false
  let opened = false

  const scheduleRetry = (ms = 3000) => {
    window.clearTimeout(retryTimer)
    retryTimer = window.setTimeout(() => void connect(), ms)
  }

  /** The jobs whose pages are open, and how many each: only their output is kept. */
  const openLogs = new Map<string, number>()
  /** Output that arrived since the last frame, by job. */
  let arrived = new Map<string, JobLogLine[]>()
  let frame = 0

  /** A chatty job sends thousands of lines a second: they reach the page once per frame. */
  const flushLogs = () => {
    frame = 0
    const logs = { ...get().logs }
    for (const [id, lines] of arrived) {
      if (!openLogs.has(id)) continue
      const cur = logs[id] ?? []
      const last = cur.at(-1)?.seq ?? -1
      const fresh = lines.filter((l) => l.seq > last)
      // The hub drops events a slow page can't take: read what is missing.
      if (cur.length && fresh.length && fresh[0].seq > last + 1) {
        get()
          .loadJob(id)
          .catch(() => undefined)
      }
      if (fresh.length) logs[id] = [...cur, ...fresh].slice(-MAX_LOG_LINES)
    }
    arrived = new Map()
    set({ logs, lastEventAt: Date.now() })
  }

  const appendLog = (jobId: string, line: JobLogLine) => {
    if (!openLogs.has(jobId)) return
    const lines = arrived.get(jobId)
    if (!lines) arrived.set(jobId, [line])
    else {
      lines.push(line)
      // No frames come while the tab is hidden: keep what the page would show.
      if (lines.length > 2 * MAX_LOG_LINES) lines.splice(0, MAX_LOG_LINES)
    }
    frame ||= requestAnimationFrame(flushLogs)
  }

  const openStream = () => {
    es?.close()
    const touch = () => set({ lastEventAt: Date.now() })
    const handlers = new Map<string, ((data: unknown) => void)[]>()
    /** Handle an event the hub sends as JSON; ones that don't parse are dropped. */
    const on = <T>(kind: string, handle: (data: T) => void) => {
      const all = handlers.get(kind) ?? []
      all.push(handle as (data: unknown) => void)
      handlers.set(kind, all)
    }
    const increment = (version: Version) => {
      const next: Partial<State> = {}
      next[version] = get()[version] + 1
      set(next)
    }
    /** Count an event that changes something of one project, when it's the current one. */
    const countForProject = (kind: string, version: Version) =>
      on<{ project: string }>(kind, (c) => {
        if (c.project === currentProjectId(get())) increment(version)
      })

    on<Node>("node", (n) => set({ nodes: { ...get().nodes, [n.id]: n } }))
    on<{ id: string }>("node_removed", ({ id }) => {
      const { [id]: _, ...nodes } = get().nodes
      set({ nodes })
    })
    on<Job>("job", (j) => get().upsertJob(j))
    on<{ job_id: string; line: JobLogLine }>("job_log", (p) =>
      appendLog(p.job_id, p.line)
    )
    on<CodeSummary>("code", (s) => {
      // Older hubs send no project: the summary is for their only repo.
      if (!s.project || s.project === currentProjectId(get())) get().setCode(s)
    })
    countForProject("checks", "checksVersion")
    countForProject("deps", "depsVersion")
    countForProject("coverage", "coverageVersion")
    countForProject("conflicts", "conflictsVersion")
    countForProject("secrets", "secretsVersion")
    on<{ project: string | null }>("settings", ({ project }) => {
      if (!project || project === currentProjectId(get()))
        increment("settingsVersion")
    })
    on("worktree_lifecycle", () => increment("worktreeLifecycleVersion"))
    on("local_service", () => increment("localServicesVersion"))
    on("resources", () => increment("resourcesVersion"))
    on("extensions", () => increment("extensionsVersion"))
    on("approvals", () => increment("approvalsVersion"))
    on("inbox", () => increment("inboxVersion"))
    on("feedback", () => increment("feedbackVersion"))
    on("mcp_keys", () => increment("mcpKeysVersion"))
    for (const kind of ["watch_event", "watch", "watch_removed"])
      on(kind, () => increment("watchVersion"))
    on("team", () => increment("teamVersion"))
    // The ledger also lists agents' watches and jobs, so those change it too.
    for (const kind of ["effects", "watch", "watch_removed", "job"])
      on(kind, () => increment("effectsVersion"))
    on<{ project: string; worktree: Worktree }>("worktree", (w) => {
      if (w.project === currentProjectId(get()))
        setWorktrees({ ...get().worktrees, [w.worktree.path]: w.worktree })
    })
    on<{ project: string; path: string }>("worktree_removed", (w) => {
      if (w.project !== currentProjectId(get())) return
      const next = { ...get().worktrees }
      delete next[w.path]
      setWorktrees(next)
    })
    on<Project>("project", (p) => get().upsertProject(p))
    on<{ id: string; default: string | null }>("project_removed", (p) => {
      const before = currentProjectId(get())
      const projects = { ...get().projects }
      delete projects[p.id]
      set({ projects, defaultProject: p.default })
      if (currentProjectId(get()) !== before) syncProject()
    })

    es = openEventStream({
      open: () => {
        set({ connection: "live" })
        touch()
        // Resync after (re)connect so nothing missed while disconnected is lost.
        void get().refresh()
        if (opened) {
          set({ reconnectVersion: get().reconnectVersion + 1 })
          for (const id of openLogs.keys())
            get()
              .loadJob(id)
              .catch(() => undefined)
        }
        opened = true
      },
      event: (kind, text) => {
        const all = handlers.get(kind)
        if (!all) return
        let data: unknown
        try {
          data = JSON.parse(text)
        } catch {
          return
        }
        for (const handle of all) handle(data)
        // Output is counted with the lines, once per frame.
        if (kind !== "job_log") touch()
      },
      end: () => {
        // The hub stopped, the connection broke or the token changed: `connect` finds out which.
        es = null
        set({ connection: "connecting" })
        scheduleRetry(1000)
      },
    })
  }

  const setWorktrees = (worktrees: Record<string, Worktree>) =>
    set({
      worktrees,
      activeWorktrees: Object.values(worktrees).filter((w) => w.active).length,
    })

  const loadWorktrees = () => {
    if (projectState(get()) !== "ok") return
    const id = currentProjectId(get())
    api.worktrees().then(
      (r) => {
        if (currentProjectId(get()) !== id || r.project !== id) return
        setWorktrees(Object.fromEntries(r.worktrees.map((w) => [w.path, w])))
        set({ worktreesRead: true, worktreesError: null })
      },
      (e: unknown) => {
        if (currentProjectId(get()) === id)
          set({ worktreesError: errorText(e) })
      }
    )
  }

  /** Point the API at the current project and load its summary. */
  const syncProject = () => {
    const id = currentProjectId(get())
    setApiProject(id)
    setWorktrees({})
    set({ worktreesRead: false, worktreesError: null })
    loadWorktrees()
    const p = id ? get().projects[id] : null
    set({ code: p?.summary ?? null, codeVersion: get().codeVersion + 1 })
    if (projectState(get()) !== "ok") return
    api.codeSummary().then(
      (s) => {
        if (currentProjectId(get()) === id) set({ code: s })
      },
      // The project's summary from the project list stays shown.
      () => undefined
    )
  }

  /** Whether the stream was closed because nobody is looking at this tab. */
  let paused = false

  /**
   * A browser allows six connections to a hub, and each tab's stream holds one, so a tab hidden
   * for a while gives its own back. Shown again, it reconnects and reloads what it missed. The
   * one tab that shows notifications stays connected.
   */
  const pauseWhenHidden = () => {
    let timer: number | undefined
    const resume = () => {
      if (!paused) return
      paused = false
      void connect()
    }
    onNotifies(resume)
    document.addEventListener("visibilitychange", () => {
      window.clearTimeout(timer)
      if (document.hidden) {
        timer = window.setTimeout(() => {
          if (get().auth !== "ok" || notifies()) return
          paused = true
          window.clearTimeout(retryTimer)
          es?.close()
          es = null
        }, HIDDEN_MS)
      } else resume()
    })
  }

  /** The hub answered: which projects it has comes with that. */
  const met = (hub: HubInfo) => {
    if (hub.projects)
      get().setProjects(hub.projects, hub.default_project ?? null)
    set({ hub, auth: "ok" })
  }

  const connect = async () => {
    if (paused) return
    window.clearTimeout(retryTimer)
    set({ connection: get().connection === "live" ? "live" : "connecting" })
    try {
      met(await api.hub())
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) return
      set({ connection: "down" })
      scheduleRetry()
      return
    }
    await get().refresh()
    if (!paused) openStream()
  }

  setApiHandlers({
    unauthorized: () => {
      es?.close()
      es = null
      set({ auth: "needs-token", connection: "down" })
    },
    networkError: () => {
      if (get().connection === "live" && es) return
      set({ connection: "down" })
    },
  })

  return {
    auth: "checking",
    connection: "connecting",
    hub: null,
    nodes: {},
    nodesLoaded: false,
    jobs: {},
    logs: {},
    code: null,
    codeVersion: 0,
    coverageVersion: 0,
    conflictsVersion: 0,
    watchVersion: 0,
    teamVersion: 0,
    reconnectVersion: 0,
    effectsVersion: 0,
    localServicesVersion: 0,
    resourcesVersion: 0,
    extensionsVersion: 0,
    secretsVersion: 0,
    settingsVersion: 0,
    approvalsVersion: 0,
    inboxVersion: 0,
    feedbackVersion: 0,
    mcpKeysVersion: 0,
    worktreeLifecycleVersion: 0,
    checksVersion: 0,
    worktrees: {},
    worktreesRead: false,
    worktreesError: null,
    activeWorktrees: 0,
    loadWorktrees,
    depsVersion: 0,
    lastEventAt: null,
    projects: {},
    defaultProject: null,
    selectedProject: null,

    start: () => {
      if (started) return
      started = true
      set({ selectedProject: initProject() })
      void connect()
      pauseWhenHidden()
      // Watchdog: a proxied or half-open SSE stream can look alive after the hub dies.
      // When events go quiet, probe the hub and reconnect if it doesn't answer.
      window.setInterval(() => {
        const { connection, lastEventAt, auth } = get()
        if (paused || auth !== "ok" || connection !== "live") return
        if (lastEventAt && Date.now() - lastEventAt < 10_000) return
        api.hub().then(
          () => set({ lastEventAt: Date.now() }),
          (err: unknown) => {
            if (err instanceof ApiError && err.status === 401) return
            es?.close()
            es = null
            set({ connection: "down" })
            scheduleRetry()
          }
        )
      }, 5_000)
    },

    submitToken: async (token) => {
      setToken(token)
      try {
        met(await api.hub())
        void connect()
        return true
      } catch (err) {
        if (err instanceof ApiError && err.status === 401) return false
        // Hub down but token saved; keep retrying.
        set({ auth: "ok", connection: "down" })
        scheduleRetry()
        return true
      }
    },

    signOut: () => {
      es?.close()
      es = null
      clearToken()
      set({ auth: "needs-token", connection: "down" })
    },

    refresh: async () => {
      const [nodes, jobs, code, projects] = await Promise.allSettled([
        api.nodes(),
        api.jobs(),
        projectState(get()) === "ok" ? api.codeSummary() : null,
        api.projects(),
      ])
      if (projects.status === "fulfilled")
        get().setProjects(projects.value.projects, projects.value.default)
      // After the project is known: worktrees are per project.
      loadWorktrees()
      if (nodes.status === "fulfilled") {
        set({
          nodes: Object.fromEntries(nodes.value.map((n) => [n.id, n])),
          nodesLoaded: true,
        })
      }
      if (jobs.status === "fulfilled") {
        set({ jobs: Object.fromEntries(jobs.value.map((j) => [j.id, j])) })
      }
      if (code.status === "fulfilled") set({ code: code.value })
      else if (code.reason instanceof ApiError && code.reason.status !== 0)
        set({ code: null })
    },

    loadJob: async (id) => {
      const { job, logs } = await api.job(id)
      get().upsertJob(job)
      if (!openLogs.has(id)) return
      // Merge fetched logs with anything that streamed in meanwhile.
      const streamed = get().logs[id] ?? []
      const bySeq = new Map<number, JobLogLine>()
      for (const l of logs) bySeq.set(l.seq, l)
      for (const l of streamed) bySeq.set(l.seq, l)
      const merged = [...bySeq.values()]
        .sort((a, b) => a.seq - b.seq)
        .slice(-MAX_LOG_LINES)
      set({ logs: { ...get().logs, [id]: merged } })
    },

    followLog: (id) => {
      openLogs.set(id, (openLogs.get(id) ?? 0) + 1)
      return () => {
        const left = (openLogs.get(id) ?? 1) - 1
        if (left > 0) {
          openLogs.set(id, left)
          return
        }
        openLogs.delete(id)
        const logs = { ...get().logs }
        delete logs[id]
        set({ logs })
      }
    },

    upsertJob: (job) => set({ jobs: { ...get().jobs, [job.id]: job } }),

    setCode: (s) => set({ code: s, codeVersion: get().codeVersion + 1 }),

    setProject: (id) => {
      if (id) localStorage.setItem(PROJECT_KEY, id)
      else localStorage.removeItem(PROJECT_KEY)
      if (id === get().selectedProject) return
      set({ selectedProject: id })
      syncProject()
    },

    upsertProject: (p) => {
      const projects = { ...get().projects }
      // Only one default: a project event that claims it clears it on the others.
      if (p.default)
        for (const k of Object.keys(projects))
          if (projects[k].default)
            projects[k] = { ...projects[k], default: false }
      projects[p.id] = p
      const before = currentProjectId(get())
      const was = projectState(get())
      set({ projects, defaultProject: p.default ? p.id : get().defaultProject })
      // Also when its folder is back.
      if (currentProjectId(get()) !== before || projectState(get()) !== was)
        syncProject()
    },

    setProjects: (list, def) => {
      const before = currentProjectId(get())
      set({
        projects: Object.fromEntries(list.map((p) => [p.id, p])),
        defaultProject: def,
      })
      const now = currentProjectId(get())
      setApiProject(now)
      if (now !== before && before !== null) syncProject()
    },
  }
})

export const sortNodes = (nodes: Record<string, Node>) =>
  Object.values(nodes).sort((a, b) =>
    a.status === b.status
      ? a.name.localeCompare(b.name)
      : a.status === "online"
        ? -1
        : 1
  )

export const sortJobs = (jobs: Record<string, Job>) =>
  Object.values(jobs).sort((a, b) => b.created_at - a.created_at)
