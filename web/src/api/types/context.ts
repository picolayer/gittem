// What the context engine knows and told agents: notes pinned to code (/api/notes) and the
// ledger of answers (/api/context/ledger). Shapes from docs/reference/api.md.

export interface NoteRow {
  note: {
    id: string
    anchor: string
    /** Other files and symbols it is about: shown there too. */
    also?: string[]
    kind: string
    /** `proposed` (an agent wrote it, nobody reviewed it) or absent (accepted). */
    status?: string
    author?: string
    created?: string
    text: string
  }
  state: {
    state: "current" | "moved" | "changed" | "orphaned"
    moved_to?: string
    path?: string
    line?: number
    why: string
    /** For a note on a pattern, a table or the like: where it is. */
    places?: NotePlaces
  }
}

/** Where a note on a pattern, a table or the like applies: the first ones, by path. `line` is 0
 * for a whole file. */
export interface NotePlaces {
  total: number
  files: number
  at: { path: string; line: number }[]
}

/** The check that would enforce a note on a pattern (/api/notes/check). */
export interface NoteCheck {
  id: string
  yaml: string
  /** What breaks it today. */
  violations: number
  files: number
  advice: string
  /** Whether it's now in .gittem/checks.yaml, turned off. */
  written: boolean
}

export interface NotesView {
  notes: NoteRow[]
  errors: string[]
  /** Lessons with the same cause, each with the rule (and check) to make of them. */
  repeated: {
    lessons: string[]
    shared: string[]
    rule: string
    check?: string
  }[]
}

/** One answer the hooks gave an agent. */
export interface LedgerEntry {
  ts: number
  session: string | null
  agent: string | null
  cwd: string | null
  moment: string
  project: string | null
  path: string | null
  items: { key: string; kind: string; chars: number; reason: string }[]
  chars: number
  /** Items left out to stay within the budget. */
  cut: unknown[]
  /** Items already said this session, not repeated. */
  repeated: number
  deny: boolean
  block: boolean
  ms: number
}

export interface Toolchain {
  tools: {
    lang: string
    job: string
    tool: string
    source: string
    units: string[]
    path: string | null
    install?: string
  }[]
  languages: Record<string, number>
}

/** `GET /api/why`: why code is like it is — notes on it, the commits that changed it, docs naming it. */
export interface WhyView {
  anchor: string
  lines: { path: string; start: number; end: number } | null
  history_of: string
  uncommitted: boolean
  notes: {
    id: string
    kind: string
    anchor: string
    relation: string
    proposed: boolean
    text: string
    file: string
  }[]
  commits: {
    commit: string
    date: string
    author: string
    subject: string
    body: string
    pr: number | null
    url: string | null
  }[]
  docs: { doc: string; lines: number[]; names: string }[]
}

/** `GET /api/docs/check`: the architecture docs against the code. */
export interface DocsCheck {
  docs: string[]
  /** Docs that record a plan or a past moment: not checked against the code. */
  records: string[]
  broken: { doc: string; line: number; kind: string; text: string }[]
  /** Deployable units (services, apps, Lambdas, jobs) that no doc names. */
  undocumented: { name: string; kind: string; root: string; files: number }[]
  units: number
  problems: number
  note: string | null
}
