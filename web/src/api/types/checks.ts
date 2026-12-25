// Enforced rules (/api/checks). Shapes from docs/reference/api.md.

import type { RuleRef } from "./rules"

export type CheckKind =
  | "forbid_pattern"
  | "require_pattern"
  | "forbid_import"
  | "require_file"
  | "forbid_file"
  | "max_lines"
  | "immutable"
  | "command"
  | "commit_message"
  | "change_together"
  | "code"
  | "generated"
  | "contract_breaks"
  | "credentials"

export interface CheckDef {
  id: string
  description: string
  kind: CheckKind
  severity: "error" | "warn"
  paths: string[]
  except: string[]
  source: string | null
  enabled: boolean
  /** Line of the check in gittem.toml. */
  line: number | null
  params: Record<string, unknown>
}

export interface CheckViolation {
  path: string
  line: number | null
  excerpt: string | null
  message: string
}

export type CheckStatus =
  "pass" | "fail" | "open" | "skipped" | "disabled" | "planned"

export interface CheckResult extends CheckDef {
  status: CheckStatus
  note: string | null
  files_checked: number
  violation_count: number
  violations: CheckViolation[]
  /** Recorded in .gittem/known/<id>.txt and still there: not reported, and not to grow. */
  known?: number
  /** Parts of the rule that do nothing: paths no file matches, exemptions no line needs. */
  idle?: string[]
  duration_us: number
}

/** A check the repository already runs without gittem, with a `kind: command` draft. */
export interface ExistingCheck {
  name: string
  run: string
  from: string
  /** CI or the pre-commit hooks run it too. */
  ci?: boolean
  toml: string
}

export interface CheckReport {
  project: string
  root: string
  config_path: string
  config_found: boolean
  mode: "tree" | "change"
  git: boolean
  base: string | null
  base_sha: string | null
  base_note: string | null
  changed_files: string[] | null
  files_scanned: number
  checked_at: number
  duration_ms: number
  parse_errors: {
    line: number | null
    column: number | null
    check: string | null
    message: string
  }[]
  checks: CheckResult[]
  /** Without a config: the repository's own checks. */
  existing?: ExistingCheck[]
  /** About the setup as a whole, not one check. */
  notes?: string[]
  summary: {
    checks: number
    passed: number
    failed: number
    errors: number
    warnings: number
    skipped: number
    violations: number
  }
  /** null without a checks file: nothing was checked. */
  ok: boolean | null
}

export interface SuggestedCheck {
  rule: string
  scope: string
  sources: RuleRef[]
  id: string
  kind: CheckKind
  confidence: "high" | "medium"
  toml: string
  explain: string
  /** What breaks the draft on the whole repository today; null where it wasn't run. */
  today: { violations: number; files: number; advice: string } | null
}

/** The known violations a check has left (/api/checks/known). */
/** A code generator, from /api/generators. Paths are from the repository's root. */
export interface Generator {
  name: string
  run: string
  dir: string
  /** The file that sets it up. */
  from: string
  inputs: string[]
  outputs: string[]
  /** Generators that write what it reads. */
  after: string[]
  status: "current" | "needed" | "cannot"
  why?: string
}

export interface KnownViolations {
  id: string
  count: number
  files: [string, number][]
  /** Oldest first: when, and how many were recorded. */
  trend: [number, number][]
}
