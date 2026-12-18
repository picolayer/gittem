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
  auth: "env" | "gh" | null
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
