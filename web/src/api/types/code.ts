// The code index: symbols, files, the dependency graph and dead code (/api/code, /api/deadcode). Shapes from docs/reference/api.md.

/** `Symbol` in API.md; renamed to avoid shadowing the JS global. */
export interface CodeSymbol {
  id: string
  name: string
  kind: string
  lang: string
  path: string
  line: number
  end_line: number
  container: string | null
}

export interface CodeSummary {
  /** Set on `code` events: which project was reindexed. */
  project?: string
  repo: string
  files: number
  symbols: number
  edges: number
  languages: Record<string, number>
  indexed_at: number
  duration_ms: number
}

export interface CodeFileInfo {
  path: string
  lang: string
  symbols: number
  lines: number
  fan_in: number
  fan_out: number
}

export interface CodeFile {
  path: string
  lang: string
  content: string
  symbols: CodeSymbol[]
}

export interface SymbolReference {
  path: string
  line: number
  col: number
  snippet: string
}

/** Uses of a symbol that don't have its name. */
export interface SymbolElsewhere {
  /** The name another language gives it (`leafCount` for `leaf_count`). */
  spelled?: { name: string; uses: ElsewhereUse[] }
  /** The routes it handles, with the code that has their path. */
  routes?: { route: string; uses: ElsewhereUse[] }[]
  /** The decorator that may hand it to a framework. */
  framework?: string
}

export interface ElsewhereUse {
  path: string
  line: number
  snippet: string
}

export interface SymbolDetail {
  symbol: CodeSymbol
  references: SymbolReference[]
  impacted_files: string[]
  elsewhere?: SymbolElsewhere | null
}

export interface CodeGraph {
  nodes: { id: string; lang: string; symbols: number; fan_in: number }[]
  edges: { source: string; target: string; weight: number }[]
}

/** One folder level of the dependency graph (`GET /api/code/graph?dir=`). */
export interface ModuleNode {
  id: string
  kind: "dir" | "file" | "outside"
  lang: string
  files: number
  symbols: number
  /** File-to-file links to and from the other nodes shown at this level. */
  uses: number
  used_by: number
  /** Links to and from files outside the folder being viewed. */
  outside_uses: number
  outside_used_by: number
}

export interface ModuleGraph {
  dir: string
  nodes: ModuleNode[]
  edges: { source: string; target: string; weight: number }[]
  hidden: number
  hidden_tests: number
}

export interface DeadSymbol {
  name: string
  kind: string
  path: string
  line: number
  end_line: number
  lines: number
  lang: string
  confidence: "high" | "medium"
}

export interface DeadFile {
  path: string
  lines: number
  symbols: number
}

export interface DeadDir {
  dir: string
  symbols: number
  lines: number
  files: number
}

export interface DeadCodeReport {
  project?: string
  symbols: DeadSymbol[]
  symbols_total: number
  symbol_lines: number
  files: DeadFile[]
  file_lines: number
  dirs: DeadDir[]
  checked_symbols: number
  duration_ms: number
}
