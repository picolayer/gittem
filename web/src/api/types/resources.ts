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

/** How one project's index is kept in the hub's memory. */
export interface ProjectMemory {
  id: string
  name: string
  /** Where its files' text is; null: the index isn't in memory. */
  text: "memory" | "disk" | null
  /** Unloaded to save memory, until someone asks for it. */
  asleep: boolean
  unused_ms: number
}

/** Memory by what holds it, at a moment (`at`, ms). */
export interface MemoryParts {
  at: number
  hub_mb: number
  /** Type checkers, linters and language servers. */
  checkers_mb: number
  /** Everything else the hub started: git, builds, tests, jobs. */
  commands_mb: number
  programs: { name: string; count: number; mb: number }[]
}

/** The hub with all it started. */
export interface MemoryProfile {
  now: MemoryParts
  /** Files the system keeps in memory for it; null where that isn't known. */
  cache_mb: number | null
  /** The latest day first. */
  days: { peak: MemoryParts; hub_mb: number; cache_mb: number | null }[]
}

/** What the hub may take of its machine's memory (`gm resources memory`). */
export interface HubMemory {
  /** `auto`, a size (`2 GB`) or a part of the machine's memory (`10%`). */
  setting: string
  allowed_mb: number
  used_mb: number
  machine_mb: number
  /** It needs more than it may use, with nothing left to give up. */
  over: boolean
  projects: ProjectMemory[]
  /** Null until the hub first looked, and from an older hub. */
  all?: MemoryProfile | null
  error: string | null
  text: string
}

/** The settings files of a checkout and of this machine (`gm config`). */
export type SettingsFiles = {
  /** The repository's `gittem.toml`; null: it has none, or it can't be used. */
  file: string | null
  sections: string[]
  /** Files of an older gittem, still read. */
  old: string[]
  problems: string[]
  /** The person's own, on this machine. */
  user: { file: string; exists: boolean; old: string[]; problems: string[] }
}
