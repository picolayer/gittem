// How good the context agents get is, and its size over time (/api/context-quality). Shapes from docs/reference/api.md.

import type { RuleRef } from "./rules"

export interface QualitySnapshot {
  day: string
  at: number
  score: number
  tokens_max: number
  bytes_standing: number
  bytes_on_demand: number
  files: number
  rules: number
  enforced: number
  violations: number
  vague: number
  duplicate_bytes: number
  stale: number
  inconsistent: number
  coverage_gaps: number
}

export interface QualityPart {
  key: string
  label: string
  score: number
  weight: number
  value: string
  hint: string
}

export interface AgentContextSize {
  id: string
  name: string
  standing_bytes: number
  standing_tokens: number
  standing_files: [string, number][]
  on_demand_bytes: number
  on_demand_files: number
  scoped_bytes: number
  rules: number
  missing: number
}

export interface SizePoint {
  at: number
  commit: string
  subject: string
  standing_bytes: number
  total_bytes: number
  files: number
}

export interface ContextQuality {
  project: string
  now: QualitySnapshot
  parts: QualityPart[]
  agents: AgentContextSize[]
  detail: {
    vague: { text: string; sources: RuleRef[] }[]
    duplicates: { text: string; copies: number; sources: RuleRef[] }[]
    failing_checks: {
      id: string
      description: string
      source: string | null
      severity: string
      violations: number
    }[]
  }
  history: QualitySnapshot[]
  size_history: SizePoint[] | null
  size_history_pending: boolean
}
