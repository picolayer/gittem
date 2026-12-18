// Test coverage (/api/coverage). Shapes from docs/reference/api.md.

export interface CoverageToolRun {
  tool: string
  unit: string
  status: "ran" | "missing" | "failed" | "skipped"
  exit: number | null
  ms: number
  detail?: string
}

export interface CoveragePoint {
  commit: string
  branch: string | null
  dirty: boolean
  scope: "full" | "affected"
  at: number
  lines: number
  covered: number
  pct: number
  files: number
  tools: string[]
}

export interface CoverageView {
  tracking: boolean
  running: boolean
  tools: {
    lang: string
    tool: string
    source: string
    installed: boolean
    install: string
    units: string[]
  }[]
  points: CoveragePoint[]
  latest: {
    commit: string
    branch: string | null
    scope: "full" | "affected"
    dirty: boolean
    at: number
    ms: number
    lines: number
    covered: number
    runs: CoverageToolRun[]
    files: { path: string; lines: number; covered: number }[]
  } | null
}

export interface CoveragePatch {
  running: boolean
  at: number
  tests: number
  ms: number
  runs: CoverageToolRun[]
  error?: string
  patch?: {
    base: string
    lines: number
    covered: number
    uncovered: [string, [number, number][]][]
    not_measured: string[]
    files: { path: string; before: number | null; now: number }[]
  }
}
