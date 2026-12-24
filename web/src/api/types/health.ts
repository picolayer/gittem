// A checkout's health: type and lint problems, failing tests, verified runs, the base moving.
// Shapes from docs/reference/api.md.

export interface Diagnostic {
  tool: string
  path: string
  line: number
  col: number
  /** error | warning */
  severity: string
  code: string
  message: string
}

export interface DiagnosticsState {
  project: string
  worktree: string
  report: {
    base: string | null
    runs: {
      tool: string
      job: string
      lang: string
      unit: string
      /** ran | missing | failed | skipped */
      status: string
      ms: number
      errors: number
      warnings: number
      detail?: string
    }[]
    new: Diagnostic[]
    existing: number
    changed_files: number
    ms: number
  } | null
  at: number
  running: boolean
  stale: boolean
  error?: string
}

/** Whether a failing test is the change's (AS12). */
export interface FailureLabel {
  test: string
  label: "introduced" | "base" | "flaky" | "environment" | "unknown"
  why: string
  url?: string
}

export interface FailuresView {
  run: {
    at: number
    cmd: string
    source: string
    failed: number
    passed: number
  } | null
  report: {
    base?: { name: string; commit: string }
    failures: FailureLabel[]
    notes?: string[]
  } | null
}

/** `GET /api/code/changes`: what the project checkout's change reaches, and the tests to run. */
export interface ChangeImpact {
  changed: {
    path: string
    status: string
    symbols: { name: string }[]
    test: boolean
  }[]
  impacted_total: number
  /** Test files to run. */
  tests: string[]
  tests_total: number
  commands: string[]
  /** Why each selected test file runs, from the changed symbol to the test. */
  reasons: Record<string, string>
  shortlist: { tests: { path: string }[]; commands: string[]; more: number }
  estimate: {
    files: number
    suite_files: number
    percent: number
    /** About how long the selection takes, from the runs gittem recorded here. */
    seconds?: number
    seconds_from?: string
  }
  /** Set when the change can affect every test: run the full suite. */
  full_suite: string | null
  /** Changes whose tests couldn't be told, each with why. */
  unfollowed?: string[]
  /** Test files that use the change from further than it was followed: not in `tests`. */
  further?: { tests: number; depth: number }
  /** Test files that load a changed file, and weren't seen to use what changed: not in `tests`. */
  loaded?: number
  /** With `deploys=true`: the deployables the change ships in, those it edits first. */
  deploys?: {
    id: string
    name: string
    /** service, web-app, lambda, job, … */
    kind: string
    /** How it ships: docker, lambda, vercel, … */
    deploy: string[]
    root: string
    /** `changed`: the change edits it; `uses`: its code imports what the change edits. */
    why: "changed" | "uses"
    files: string[]
    files_total: number
  }[]
}
