// Worktrees and their lifecycle (/api/worktrees). Shapes from docs/reference/api.md.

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
  /** Files it deletes or mostly rewrites that the base changed since the branch started. */
  dropped?: {
    base: string
    files: {
      path: string
      how: "deleted" | "rewritten"
      now?: string
      lines_gone: number
      lines: number
      commits: { commit: string; subject: string; merged: boolean }[]
    }[]
    not_checked?: string
  }
  /** Credentials in its commits that a remote has, without their values. */
  leaked?: {
    path: string
    line: number | null
    what: string
    starts: string | null
    commit: string | null
    pushed: string | null
  }[]
  checked_at: number
  error: string | null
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

/** What an agent may do on its own: only read, also edit files, or also run commands. */
export type AgentMode = "plan" | "edit" | "auto"

/** The last agent the hub started in a worktree. */
export interface AgentRun {
  path: string
  agent: string
  mode: AgentMode
  task: string
  started_at: number
  state: "stopped" | "starting" | "running" | "stopping" | "exited" | "failed"
  exit_code: number | null
  ended_at: number | null
  /** The command that opens its session in a terminal. */
  resume: string | null
}

export interface WorktreeAgents {
  /** Those installed on this machine. */
  agents: { id: string; name: string; modes: AgentMode[] }[]
  runs: AgentRun[]
}

/** Uncommitted work kept before a command threw it away, or at the end of a turn. */
export interface WorktreeSnapshot {
  id: string
  at: number
  /** "before `git reset --hard`", "end of a turn". */
  reason: string
  kind: "command" | "turn" | "back"
  before?: string
  session?: string
  agent?: string
  branch: string | null
  head: string | null
  head_moved: boolean
  /** Files with uncommitted changes in it. */
  files: number
  /** What going back would do, the first 200. */
  differs: { path: string; how: "changes" | "returns" | "goes" }[]
  differ: number
  left_out: { path: string; why: string }[]
  stashes: { oid: string; message: string }[]
}

export interface WorktreeBack {
  path: string
  id: string
  /** The snapshot of how it was until now. */
  undo: string
  written: number
  removed: number
  notes: string[]
}
