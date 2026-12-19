// Watches on pull requests and branches (/api/watches). Shapes from docs/reference/api.md.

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
  | "ready"
  | "not_ready"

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
