// Jobs run on nodes (/api/jobs). Shapes from docs/reference/api.md.

export type JobStatus =
  "queued" | "running" | "succeeded" | "failed" | "cancelled"

export interface Job {
  id: string
  command: string
  node_id: string
  node_name: string
  placement: "auto" | "manual"
  placement_reason: string
  status: JobStatus
  exit_code: number | null
  created_at: number
  started_at: number | null
  finished_at: number | null
  sync: boolean
  log_lines: number
  /** Project the job ran in. Missing on hubs older than projects. */
  project?: string | null
  project_name?: string | null
  /** Affected-tests jobs: what the change selected. */
  selection?: JobSelection
  /** The agent that asked for it; missing or null: a person. */
  agent?: string | null
  /** Secrets stage the command ran with. */
  stage?: string | null
}

export interface JobSelection {
  base: string | null
  base_sha: string | null
  rev: string | null
  changed_files: number
  /** Test paths run; 0 on a full-suite run. */
  tests: number
  tests_total: number
  full_suite: string | null
  uncovered: number
  /** Changes whose tests couldn't be told, each with why. */
  unfollowed?: string[]
  analyze_ms: number
}

export interface JobLogLine {
  seq: number
  stream: "stdout" | "stderr" | "system"
  text: string
  ts: number
}

export interface CreateJobRequest {
  command: string
  /** A node's id, or "auto" to let the hub pick one. */
  node: string
  sync?: boolean
  project?: string
  /** Run only the tests the change affects; `command` may use `{tests}` for the selected paths. */
  affected?: boolean | { base?: string; depth?: number }
  /** Run the command with this stage's secrets (`gm run --stage`). */
  stage?: string
}

/** POST /api/jobs with `affected` when no test is affected: no job is created. */
export interface SkippedJob {
  skipped: true
  reason: string
  selection: JobSelection
}
