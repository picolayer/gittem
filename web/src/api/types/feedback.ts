// What agents and people report about gittem (/api/feedback). Shapes from docs/reference/api.md.

export type FeedbackKind =
  "bug" | "request" | "irrelevant" | "wrong" | "helpful"

/** One time a report was made. `text` is an agent's words: show it as plain text. */
export interface FeedbackSaid {
  at: number
  text: string
  /** None: a person. */
  agent: string | null
  session: string | null
  project: string | null
  branch: string | null
  version: string
  about: { what: string; sort: string; tool: boolean } | null
  /** What the session was given just before, oldest first. */
  before: { at: number; what: string; why: string; tool: boolean }[]
}

export interface FeedbackReport {
  id: string
  kind: FeedbackKind
  first_at: number
  last_at: number
  count: number
  done_at: number | null
  /** The agent that marked it done; none: a person. */
  done_by: string | null
  projects: string[]
  /** The last few times it was made, the newest last. */
  said: FeedbackSaid[]
}

/** A kind of context item, or a tool: how often it was given and what was said of it. */
export interface FeedbackCount {
  kind: string
  tool: boolean
  label: string
  /** The setting in .gittem/project.yaml that turns it off, when there is one. */
  setting: string | null
  /** None for a tool: what it answers isn't counted. */
  given: number | null
  tokens: number | null
  irrelevant: number
  wrong: number
  helpful: number
}

export interface FeedbackView {
  reports: FeedbackReport[]
  counts: { since: number; projects: Record<string, FeedbackCount[]> }
}

/** A report as a GitHub issue, for a person to read and submit. */
export interface FeedbackIssue {
  repo: string
  title: string
  body: string
  url: string
}
