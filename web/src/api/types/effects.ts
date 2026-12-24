// What agents did outside their repositories (/api/effects). Shapes from docs/reference/api.md.

/** One thing an agent left outside the repository, with the command that undoes it. */
export interface Effect {
  /** `fx-…` for the ledger, `w-…` for a hub watch, `job-…` for a hub job. */
  id: string
  at: number
  session: string | null
  agent: string | null
  project: string | null
  /** The checkout the agent ran it in. */
  cwd: string | null
  /** container, compose, database, background, watch, job, worktree, cluster, schedule, kept_data,
   *  install, deploy, cloud, github, pull_request, issue, release, branch, tag, … */
  kind: string
  what: string
  undo: string | null
  url: string | null
  /** Only on this machine (a container, a server), not somewhere shared. */
  here: boolean
  /** What it's on (a container engine, a database server) didn't say whether it's still there. */
  unsure?: boolean
  closed_at: number | null
  closed_by: string | null
  open: boolean
}

export interface EffectsView {
  effects: Effect[]
  total: number
  text: string
}
