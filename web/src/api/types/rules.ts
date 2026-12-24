// Agent rules and MCP configs (/api/rules, /api/mcp). Shapes from docs/reference/api.md.

import type { CheckDef, SuggestedCheck } from "./checks"

export type AgentId =
  | "claude"
  | "codex"
  | "cursor"
  | "copilot"
  | "gemini"
  | "windsurf"
  | "cline"
  | "continue"
  | "junie"
  | "roo"
  | "aider"
  | "opencode"

export interface RuleItem {
  text: string
  norm: string
  line: number
  section: string | null
  /** Ids of checks in gittem.toml that enforce this rule. */
  enforced_by: string[]
}

export interface RuleRef {
  path: string
  line: number
  text: string
}

export interface RuleFile {
  path: string
  kind: string
  kind_label: string
  agents: AgentId[]
  scope: string
  size: number
  lines: number
  headings: { level: number; text: string; line: number }[]
  rules: RuleItem[]
  symlink_to: string | null
  is_pointer: boolean
  on_demand: boolean
  personal: boolean
  applies_to: string | null
  /** Loaded only for files matching `applies_to`, not in every session. */
  path_scoped: boolean
  always_apply: boolean | null
  description: string | null
  content: string | null
}

export type FindingKind =
  | "missing"
  | "drift"
  | "conflict"
  | "duplicate"
  | "pointer"
  | "uncovered"
  | "config"
  | "stale"
  | "inconsistent"
  | "bloat"
  | "silent"
  | "hooks"

export interface Finding {
  kind: FindingKind
  severity: "warning" | "info"
  scope: string
  title: string
  detail: string
  present_in: string[]
  missing_for: AgentId[]
  missing_files: string[]
  rules: RuleRef[]
}

export interface AgentCoverage {
  id: AgentId
  name: string
  reads: string
  /** The documentation `reads` is from, and when it was checked. */
  source: string
  checked: string
  files: string[]
  rules: number
  missing: number
  has_instructions: boolean
  note: string | null
}

export interface UnifiedRule {
  text: string
  norm: string
  scope: string
  sources: RuleRef[]
  agents: AgentId[]
  missing_for: AgentId[]
  enforced_by: string[]
}

export interface RulesReport {
  project: string
  root: string
  scanned_at: number
  duration_ms: number
  files: RuleFile[]
  agents: AgentCoverage[]
  findings: Finding[]
  pointers: {
    from: string
    to: string
    kind: "symlink" | "import" | "reference"
  }[]
  unified: UnifiedRule[]
  checks: {
    found: boolean
    path: string
    defs: CheckDef[]
    errors: number
    enforced_rules: number
  }
  suggested_checks: SuggestedCheck[]
}

export interface McpServer {
  name: string
  agent: AgentId
  file: string
  transport: "stdio" | "http" | "sse"
  command: string | null
  url: string | null
  /** Names only; the hub never returns values. */
  env_keys: string[]
  header_keys: string[]
  disabled: boolean
}

/** Keys that let agents on other machines read code from the hub over MCP. */
export interface McpKeysView {
  /** Where agents reach the hub, as far as it knows. */
  address: string
  keys: {
    id: string
    name: string
    /** Ids of the projects it opens; null: every one. */
    projects: string[] | null
    created_at: number
    /** null: not since the hub started. */
    used_at: number | null
  }[]
}

export interface McpReport {
  project: string
  root: string
  scanned_at: number
  files: {
    path: string
    agents: AgentId[]
    servers: number
    error: string | null
  }[]
  agents_with_config: AgentId[]
  servers: McpServer[]
  matrix: {
    name: string
    agents: AgentId[]
    missing_for: AgentId[]
    variants: number
  }[]
  findings: Finding[]
}
