// `GET /api/changelog`: the entries waiting for the next release, and whether a checkout's
// change has the entry it needs (`gm changelog pending` and `gm changelog check`).

export interface ChangelogEntry {
  id: string
  /** A Conventional Commits type: feat, fix, perf, … */
  type: string
  /** true, false (checked: callers keep working), or null (not said) */
  breaking: boolean | null
  scope: string | null
  text: string
}

export interface ChangelogView {
  pending: {
    entries: ChangelogEntry[]
    invalid: string[]
    /** none | patch | minor | major */
    bump: string
  }
  check: {
    ok: boolean
    problems: string[]
    /** Entries this change adds or edits. */
    entries: ChangelogEntry[]
    /** What gittem would write, when the change needs an entry and has none. */
    draft: ChangelogEntry | null
    bump: string
    changes: number
  } | null
  check_error?: string
}
