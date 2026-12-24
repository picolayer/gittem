// The hub, its nodes and projects. Shapes from docs/reference/api.md.

import type { CodeSummary } from "./code"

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
  /** gittem's own processes: percent of the machine's CPU, and memory. Null or missing: not reported. */
  gittem_cpu?: number | null
  gittem_mem_mb?: number | null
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
  /** The hub runs on this machine. */
  hub?: boolean
  /** Takes jobs. Missing on older hubs, where every online node does. */
  runs_jobs?: boolean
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
  /** When it was first seen to be in error, and whether that is because its folder isn't there. */
  error_at?: number | null
  gone?: boolean
  summary: CodeSummary | null
  /** Its index was unloaded to save memory, and comes back when asked for. */
  asleep?: boolean
}
