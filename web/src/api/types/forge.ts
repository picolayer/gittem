// Pull requests, pipelines, issues and boards from the forge (/api/forge). Shapes from docs/reference/api.md.

/** A project's remote on a forge (GitHub today). */
export interface ForgeRepo {
  provider: string
  host: string
  owner: string
  name: string
  web_url: string
}

export interface ChangeRequest {
  number: number
  title: string
  url: string
  author: string
  state: "open" | "draft" | "merged" | "closed"
  branch: string
  base: string
  created_at: string
  updated_at: string
  additions: number
  deletions: number
  review: "approved" | "changes_requested" | "review_required" | "none"
  checks: "success" | "failure" | "pending" | "none"
  labels: string[]
}

export interface PipelineRun {
  id: number
  workflow: string
  title: string
  url: string
  branch: string
  event: string
  status: string
  conclusion: string | null
  /** It failed only because no runner picked up a job. */
  no_runner: boolean
  actor: string
  sha: string
  started_at: string
  updated_at: string
  number: number
}

export interface ForgeIssue {
  number: number
  title: string
  url: string
  author: string
  created_at: string
  updated_at: string
  labels: string[]
  assignees: string[]
  comments: number
}

export interface Board {
  title: string
  url: string
  number: number
  items: number
  columns: {
    name: string
    items: {
      title: string
      kind: "issue" | "pull_request" | "draft"
      number: number | null
      url: string | null
      state: string | null
    }[]
  }[]
}

export interface ForgeView {
  repo: ForgeRepo | null
  auth: "env" | "gh" | "app" | null
  error: string | null
  fetched_at: number
  duration_ms: number
  open_pulls: ChangeRequest[]
  open_pulls_total: number
  recent_pulls: ChangeRequest[]
  runs: PipelineRun[]
  issues: ForgeIssue[]
  issues_total: number
  boards: Board[]
}

/** `GET /api/ready`: whether a pull request is ready to merge by the repository's own rules. */
export interface ReadyVerdict {
  state: "ready" | "waiting" | "blocked" | "merged" | "closed"
  pr: number
  url: string
  branch: string
  head: string
  /** What holds. */
  done: string[]
  /** What's still coming: CI running, a review due. */
  waiting: string[]
  /** What needs the author. */
  blockers: string[]
  /** Review threads still to answer. */
  threads: {
    path: string
    line: number | null
    author: string
    text: string
    url: string
  }[]
  /** Reviews not waited for, and why. */
  skipped: string[]
  /** Worth reading before merging, without holding it up. */
  notes?: string[]
  recheck_at: number | null
  /** Where the definition came from, in words. */
  definition: string
  /** GitHub's own merge state, and what it means for this pull request. */
  github: {
    merge_state: string
    /** Whether GitHub's merge button would merge it now. */
    can_merge: boolean
    meaning: string
  } | null
}

export interface ReadyView {
  title: string
  detail?: string
  verdict: ReadyVerdict | null
}
