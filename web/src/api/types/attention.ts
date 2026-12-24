// What needs a look now (/api/attention). Shapes from docs/reference/api.md.

import type { WatchEvent } from "./watches"

/** Each part is null while it's still being computed (cold hub) or isn't available. */
export interface Attention {
  project: string
  /** Parts that are null because they are still being computed; older hubs don't send it. */
  pending?: string[]
  conflicts: {
    high: number
    low: number
    rebase: number
    hotspots: number
    breaks?: number
    /** Pairs of work adding a definition of the same new name; older hubs don't send it. */
    twins?: number
    /** Migrations in flight in the place of another; older hubs don't send it. */
    migrations?: number
    work: number
    computed_at: number
  } | null
  worktrees: { total: number; active: number; dirty: number; merged: number }
  watches: { active: number; events_24h: number; last: WatchEvent | null }
  /** What agents left outside the repository; older hubs don't send it. */
  effects?: { open: number; leftovers: number }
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
    /** What `vulnerable`, `deprecated` and `outdated` are worth; older hubs don't send these. */
    total?: number
    public?: number
    advisories_unchecked?: number
    registry_unchecked?: number
    /** none | running | done | partial | offline */
    lookup?: string
  } | null
  dead_code: { symbols: number; files: number; lines: number } | null
  comments: {
    todo: number
    commented_out: number
    suppressions: number
    stale_refs: number
  } | null
}
