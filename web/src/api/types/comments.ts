// Comment analysis (/api/comments). Shapes from docs/reference/api.md.

export interface CommentItem {
  path: string
  line: number
  text: string
  test: boolean
}

export interface CommentMarker {
  kind: "TODO" | "FIXME" | "HACK" | "XXX" | "BUG" | "DEPRECATED" | "OPTIMIZE"
  path: string
  line: number
  text: string
  owner: string | null
  issue: string | null
  test: boolean
}

export interface CommentedOutBlock {
  path: string
  line: number
  end_line: number
  lines: number
  preview: string[]
  test: boolean
}

export interface CommentSuppression {
  kind: string
  path: string
  line: number
  rules: string[]
  text: string
  test: boolean
}

export interface CommentTotals {
  files: number
  code_lines: number
  comment_lines: number
  markers: number
  placeholders: number
  commented_out: number
  suppressions: number
  stale_refs: number
  public: number
  documented: number
}

export interface CommentDirStats {
  dir: string
  files: number
  code_lines: number
  comment_lines: number
  markers: number
  commented_out: number
  suppressions: number
  placeholders: number
  public: number
  documented: number
}

export interface CommentsReport {
  project: string
  files: number
  code_lines: number
  comment_lines: number
  doc_lines: number
  markers: CommentMarker[]
  marker_counts: Record<string, number>
  placeholders: CommentItem[]
  commented_out: CommentedOutBlock[]
  commented_out_lines: number
  commented_out_total: number
  suppressions: CommentSuppression[]
  suppression_counts: {
    kind: string
    count: number
    rules: [string, number][]
  }[]
  suppressions_total: number
  stale_refs: CommentItem[]
  stale_refs_total: number
  public: number
  documented: number
  undocumented: {
    name: string
    kind: string
    path: string
    line: number
    used_by: number
  }[]
  dirs: CommentDirStats[]
  without_tests: CommentTotals
  duration_ms: number
}
