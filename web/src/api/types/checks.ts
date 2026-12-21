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

export interface CheckDef {
  id: string
  description: string
  kind: CheckKind
  severity: "error" | "warn"
  paths: string[]
  except: string[]
  source: string | null
  enabled: boolean
  /** Line of the check in .gittem/checks.yaml. */
  line: number | null
  params: Record<string, unknown>
}

export interface CheckViolation {
  path: string
  line: number | null
  excerpt: string | null
  message: string
}

export type CheckStatus = "pass" | "fail" | "skipped" | "disabled" | "planned"

export interface CheckResult extends CheckDef {
  status: CheckStatus
  note: string | null
  files_checked: number
  violation_count: number
  violations: CheckViolation[]
  duration_us: number
}

/** A check the repository already runs without gittem, with a `kind: command` draft. */
export interface ExistingCheck {
  name: string
  run: string
  from: string
  yaml: string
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
  yaml: string
  explain: string
}
