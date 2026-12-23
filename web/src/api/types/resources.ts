/** Resources on demand (spec §7.12): what this machine runs for agents. */

export type ResourceManage = "auto" | "always" | "never"

export interface ResourceLease {
  /** An agent session's id, or `cli` / `gui` for a person. */
  owner: string
  agent: string | null
  project: string | null
  cwd: string | null
  since: number
  last: number
  ends_at: number
}

export interface Resource {
  name: string
  title: string
  /** null: not checked. */
  running: boolean | null
  starting_since: number | null
  started_by_gittem: number | null
  manage: ResourceManage
  idle_minutes: number
  can_start: boolean
  commands: string[]
  leases: ResourceLease[]
  /** What keeps it running although no session uses it. */
  kept: string[]
  ran_ms_24h: number
  log: { at: number; what: string }[]
}

export interface ResourcesView {
  resources: Resource[]
  config_error: string | null
  config_file: string
  text: string
}

/** A compile or package cache a tool of the project has (`gm cache builds`). */
export interface BuildCache {
  tool: string
  title: string
  /** What it keeps: "compiled crates", "packages". */
  keeps: string
  state: "on" | "per-worktree" | "off" | "not-installed"
  /** gittem turns it on and off itself. */
  managed: boolean
  why: string
  /** What to do to turn it on or share it. */
  fix?: string
  dir?: string
  bytes?: number
  limit?: number
  counts?: { hits: number; misses: number; saved_ms?: number }
}

export interface BuildCaches {
  caches: BuildCache[]
  config_error: string | null
  config_file: string
  text: string
}
