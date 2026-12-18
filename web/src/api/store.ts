import { create } from "zustand"

import {
  api,
  ApiError,
  eventsUrl,
  setApiHandlers,
  setApiProject,
} from "./client"
import { clearToken, initToken, setToken } from "./token"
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
export type Connection = "connecting" | "live" | "down"

const MAX_LOG_LINES = 5000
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
  /** Bumped when a local service starts, becomes ready, stops or exits. */
  localServicesVersion: number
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
  /** How many of them something is writing to right now. */
  activeWorktrees: number
}

interface Actions {
  start: () => void
  submitToken: (token: string) => Promise<boolean>
  signOut: () => void
  refresh: () => Promise<void>
  loadJob: (id: string) => Promise<void>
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

export const useHub = create<State & Actions>()((set, get) => {
  let es: EventSource | null = null
  let retryTimer: number | undefined
  let started = false

  const scheduleRetry = (ms = 3000) => {
    window.clearTimeout(retryTimer)
    retryTimer = window.setTimeout(() => void connect(), ms)
  }

  const appendLog = (jobId: string, line: JobLogLine) => {
    const cur = get().logs[jobId]
    if (!cur) {
      set({ logs: { ...get().logs, [jobId]: [line] } })
      return
    }
    const last = cur[cur.length - 1]
    if (last && line.seq <= last.seq) return
    const next =
      cur.length >= MAX_LOG_LINES
        ? [...cur.slice(-MAX_LOG_LINES + 1), line]
        : [...cur, line]
    set({ logs: { ...get().logs, [jobId]: next } })
  }

  const openStream = () => {
    es?.close()
    const source = new EventSource(eventsUrl())
    es = source
    const touch = () => set({ lastEventAt: Date.now() })
    source.onopen = () => {
      set({ connection: "live" })
      touch()
      // Resync after (re)connect so nothing missed while disconnected is lost.
      void get().refresh()
    }
    source.onerror = () => {
      if (es !== source) return
      if (source.readyState === EventSource.CLOSED) {
        // Browser gave up (e.g. server down or 401). Probe and retry ourselves.
        set({ connection: "down" })
        es = null
        scheduleRetry()
      } else {
        set({ connection: "connecting" })
      }
    }
    const parse = <T>(e: MessageEvent): T | null => {
      try {
        return JSON.parse(e.data as string) as T
      } catch {
        return null
      }
    }
    source.addEventListener("node", (e) => {
      const n = parse<Node>(e as MessageEvent)
      if (n) set({ nodes: { ...get().nodes, [n.id]: n } })
      touch()
    })
    source.addEventListener("job", (e) => {
      const j = parse<Job>(e as MessageEvent)
      if (j) get().upsertJob(j)
      touch()
    })
    source.addEventListener("job_log", (e) => {
      const p = parse<{ job_id: string; line: JobLogLine }>(e as MessageEvent)
      if (p) appendLog(p.job_id, p.line)
      touch()
    })
    source.addEventListener("code", (e) => {
      const s = parse<CodeSummary>(e as MessageEvent)
      // Older hubs send no project: the summary is for their only repo.
      if (s && (!s.project || s.project === currentProjectId(get())))
        get().setCode(s)
      touch()
    })
    source.addEventListener("checks", (e) => {
      const c = parse<{ project: string }>(e as MessageEvent)
      if (c && c.project === currentProjectId(get()))
        set({ checksVersion: get().checksVersion + 1 })
      touch()
    })
    source.addEventListener("worktree_lifecycle", () => {
      set({ worktreeLifecycleVersion: get().worktreeLifecycleVersion + 1 })
      touch()
    })
    source.addEventListener("local_service", () => {
      set({ localServicesVersion: get().localServicesVersion + 1 })
      touch()
    })
    source.addEventListener("deps", (e) => {
      const c = parse<{ project: string }>(e as MessageEvent)
      if (c && c.project === currentProjectId(get()))
        set({ depsVersion: get().depsVersion + 1 })
      touch()
    })
    source.addEventListener("coverage", (e) => {
      const c = parse<{ project: string }>(e as MessageEvent)
      if (c && c.project === currentProjectId(get()))
        set({ coverageVersion: get().coverageVersion + 1 })
      touch()
    })
    source.addEventListener("conflicts", (e) => {
      const c = parse<{ project: string }>(e as MessageEvent)
      if (c && c.project === currentProjectId(get()))
        set({ conflictsVersion: get().conflictsVersion + 1 })
      touch()
    })
    for (const kind of ["watch_event", "watch", "watch_removed"]) {
      source.addEventListener(kind, () => {
        set({ watchVersion: get().watchVersion + 1 })
        touch()
      })
    }
    source.addEventListener("team", () => {
      set({ teamVersion: get().teamVersion + 1 })
      touch()
    })
    source.addEventListener("worktree", (e) => {
      const w = parse<{ project: string; worktree: Worktree }>(
        e as MessageEvent
      )
      if (w && w.project === currentProjectId(get()))
        setWorktrees({ ...get().worktrees, [w.worktree.path]: w.worktree })
      touch()
    })
    source.addEventListener("worktree_removed", (e) => {
      const w = parse<{ project: string; path: string }>(e as MessageEvent)
      if (w && w.project === currentProjectId(get())) {
        const next = { ...get().worktrees }
        delete next[w.path]
        setWorktrees(next)
      }
      touch()
    })
    source.addEventListener("project", (e) => {
      const p = parse<Project>(e as MessageEvent)
      if (p) get().upsertProject(p)
      touch()
    })
    source.addEventListener("project_removed", (e) => {
      const p = parse<{ id: string; default: string | null }>(e as MessageEvent)
      if (p) {
        const before = currentProjectId(get())
        const projects = { ...get().projects }
        delete projects[p.id]
        set({ projects, defaultProject: p.default })
        if (currentProjectId(get()) !== before) syncProject()
      }
      touch()
    })
  }

  const setWorktrees = (worktrees: Record<string, Worktree>) =>
    set({
      worktrees,
      activeWorktrees: Object.values(worktrees).filter((w) => w.active).length,
    })

  const loadWorktrees = () => {
    const id = currentProjectId(get())
    api.worktrees().then(
      (r) => {
        if (currentProjectId(get()) === id && r.project === id)
          setWorktrees(Object.fromEntries(r.worktrees.map((w) => [w.path, w])))
      },
      () => {}
    )
  }

  /** Point the API at the current project and load its summary. */
  const syncProject = () => {
    const id = currentProjectId(get())
    setApiProject(id)
    setWorktrees({})
    loadWorktrees()
    const p = id ? get().projects[id] : null
    set({ code: p?.summary ?? null, codeVersion: get().codeVersion + 1 })
    api.codeSummary().then(
      (s) => {
        if (currentProjectId(get()) === id) set({ code: s })
      },
      () => {}
    )
  }

  const connect = async () => {
    window.clearTimeout(retryTimer)
    set({ connection: get().connection === "live" ? "live" : "connecting" })
    try {
      const hub = await api.hub()
      set({ hub, auth: "ok" })
      if (hub.projects)
        get().setProjects(hub.projects, hub.default_project ?? null)
    } catch (err) {
      if (err instanceof ApiError && err.status === 401) return
      set({ connection: "down" })
      scheduleRetry()
      return
    }
    await get().refresh()
    openStream()
  }

  setApiHandlers({
    unauthorized: () => {
      es?.close()
      es = null
      set({ auth: "needs-token", connection: "down" })
    },
    networkError: () => {
      if (get().connection === "live" && es?.readyState === EventSource.OPEN)
        return
      set({ connection: "down" })
    },
  })

  return {
    auth: "checking",
    connection: "connecting",
    hub: null,
    nodes: {},
    jobs: {},
    logs: {},
    code: null,
    codeVersion: 0,
    coverageVersion: 0,
    conflictsVersion: 0,
    watchVersion: 0,
    teamVersion: 0,
    localServicesVersion: 0,
    worktreeLifecycleVersion: 0,
    checksVersion: 0,
    worktrees: {},
    activeWorktrees: 0,
    depsVersion: 0,
    lastEventAt: null,
    projects: {},
    defaultProject: null,
    selectedProject: null,

    start: () => {
      if (started) return
      started = true
      initToken()
      set({ selectedProject: initProject() })
      void connect()
      // Watchdog: a proxied or half-open SSE stream can look alive after the hub dies.
      // When events go quiet, probe the hub and reconnect if it doesn't answer.
      window.setInterval(() => {
        const { connection, lastEventAt, auth } = get()
        if (auth !== "ok" || connection !== "live") return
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
        const hub = await api.hub()
        set({ hub, auth: "ok" })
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
        api.codeSummary(),
        api.projects(),
      ])
      if (projects.status === "fulfilled")
        get().setProjects(projects.value.projects, projects.value.default)
      // After the project is known: worktrees are per project.
      loadWorktrees()
      if (nodes.status === "fulfilled") {
        set({ nodes: Object.fromEntries(nodes.value.map((n) => [n.id, n])) })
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
      set({ projects, defaultProject: p.default ? p.id : get().defaultProject })
      if (currentProjectId(get()) !== before) syncProject()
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
