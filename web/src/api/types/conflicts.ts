// Conflicts between pieces of work (/api/conflicts). Shapes from docs/reference/api.md.

export interface ConflictWork {
  /** Worktree path, or `pr:<number>`. */
  id: string
  kind: "worktree" | "pull_request"
  branch: string | null
  label: string
  agent: string | null
  pr: number | null
  main: boolean
  active: boolean
  files: number
  mass_change: boolean
  /** The branch it merges into. */
  target: string
  /** Files where the target changed the same lines since this work started. */
  base_conflicts: string[]
  base_touched: number
  behind: number
}

export interface FileOverlap {
  path: string
  /** `whole`: a file git can't merge, like an image, changed on both sides. */
  kind: "lines" | "added" | "whole" | "rebase" | "file"
  /** [a first, a last, b first, b last] in the target's line numbers. */
  ranges: [number, number, number, number][]
}

export interface Overlap {
  a: string
  b: string
  risk: "high" | "low"
  files: FileOverlap[]
}

/** A generated file several change: written again after the merge, so no conflict. */
export interface Regenerated {
  path: string
  generator: string
  work: string[]
}

export interface Hotspot {
  path: string
  work: string[]
  kind:
    "lockfile" | "changelog" | "generated" | "registry" | "migration" | "file"
  advice: string
}

/**
 * One piece of work stops defining a name that another starts using: both merge cleanly and
 * the second one doesn't build.
 */
export interface Break {
  /** The work that removes the definition (a work id). */
  removes: string
  /** The work that starts using it. */
  user: string
  name: string
  defined_in: string
  /** `path:line` of the first new use. */
  used_at: string
}

/**
 * Two pieces of work each add a definition of the same new name in one folder: whichever merges
 * second defines it twice, or keeps a second copy of one helper.
 */
export interface Twin {
  /** The two pieces of work (work ids). */
  a: string
  b: string
  name: string
  /** `path:line` of each one's definition. */
  a_at: string
  b_at: string
}

/** Two migrations that want the same place in a database's history, as one side sees it. */
export interface MigrationFork {
  /** Alembic, Django, SQL, Flyway, … */
  tool: string
  /** parent: both come after it; number: both have it; late: the other has a later one. */
  kind: "parent" | "number" | "late"
  parent: string
  /** Paths of its own migration and the other one. */
  mine: string
  theirs: string
  /** What to change in its own once the other is in. */
  fix: string
}

/**
 * Work whose new migration takes the place of another's: git merges both and the database's
 * history has two heads, which fails when it's deployed.
 */
export interface MigrationClash {
  a: string
  /** Null when the other migration is in the target already. */
  b: string | null
  target: string
  for_a: MigrationFork
  for_b: MigrationFork | null
}

export interface ConflictReport {
  project: string
  pending?: boolean
  base: string | null
  work: ConflictWork[]
  overlaps: Overlap[]
  hotspots: Hotspot[]
  regenerated?: Regenerated[]
  /** Removals other work starts using; older hubs don't send it. */
  breaks?: Break[]
  /** Pairs adding the same new name; older hubs don't send it. */
  twins?: Twin[]
  /** Migrations in one place of the history; older hubs don't send it. */
  migrations?: MigrationClash[]
  in_flight: Record<string, string[]>
  computed_at: number
  duration_ms: number
}

/** `GET /api/conflicts?summary=true`: risk per piece of work that has any. */
export interface ConflictSummary {
  project: string
  pending?: boolean
  computed_at: number
  work: {
    id: string
    kind: "worktree" | "pull_request"
    pr: number | null
    branch: string | null
    /** Pairs with another piece of work changing the same lines. */
    high: number
    /** Pairs touching the same files in different places. */
    low: number
    /** Files its target changed on the same lines since it started. */
    rebase: number
    /** Breaks it is part of, removing or using. */
    breaks?: number
    /** Pairs it is part of that add the same new name. */
    twins?: number
    /** Migrations it adds in the place of another's. */
    migrations?: number
  }[]
}
