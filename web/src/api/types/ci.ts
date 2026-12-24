// CI reports, job times and escapes (/api/ci). Shapes from docs/reference/api.md.

/** `GET /api/ci/report`: where the time goes between push and merge. */
export interface CiReport {
  repo: string
  since: string
  prs: number
  runs_read: number
  /** Runs GitHub counted in the period, and how many were read: fewer read is partial. */
  runs_counted: number
  runs_listed: number
  /** PRs none of whose runs were found: their wait and runs are null. */
  prs_without_runs: number
  truncated: boolean
  unread: number
  wait_median_s: number
  wait_p90_s: number
  wait_total_s: number
  runs_per_pr_median: number
  prs_with_failure: number
  passed_on_rerun: number
  /** Runs GitHub ended because no runner picked up a job: no failure here. */
  no_runner: number
  no_runner_labels: [string, number][]
  merged_while_running: number
  merged_while_red: number
  base_moves_median: number
  prs_updated_from_base: number
  runs_after_base_updates: number
  by_author: {
    author: string
    kind: string
    prs: number
    wait_median_s: number
    runs: number
    prs_with_failure: number
  }[]
  pulls: {
    number: number
    title: string
    author: string
    url: string
    wait_s: number | null
    open_s: number
    runs: number | null
    failed_runs: number
    reruns: number
    merged_while_running: boolean
    merged_while_red: boolean
    base_moves: number
    base_updates: number
  }[]
  workflows: {
    workflow: string
    runs: number
    failed: number
    duration_median_s: number
    passed_on_rerun: number
  }[]
  slowest: {
    workflow: string
    url: string
    duration_s: number
    job: string
    job_s: number
    job_setup_s: number
    path: string[]
  }[]
}

export interface CiJobTimes {
  name: string
  conclusion: string
  queued_s: number
  total_s: number
  setup_s: number
  test_s: number
  other_s: number
  on_path: boolean
}

export interface CiShardGroup {
  group: string
  shards: [string, number][]
  slowest: string
  max_s: number
  mean_s: number
  setup_mean_s: number
  balanced_s: number
  saving_s: number
  /** A shard whose setup took far longer than the others': job, its setup, the median setup. */
  slow_setup?: [string, number, number]
}

export interface CiRunTimes {
  id: number
  workflow: string
  url: string
  duration_s: number
  path: string[]
  jobs: CiJobTimes[]
  shards: CiShardGroup[]
}

export interface CiEscapeSuspect {
  number: number
  title: string
  author: string
  url: string
  reason:
    "not_run" | "stale" | "job_not_run" | "merged_red" | "merge_skew" | "passed"
  why: string
  verified?: string
}

export interface CiEscapes {
  repo: string
  base: string
  since: string
  days: number
  push_runs: number
  failed_push_runs: number
  no_runner_runs: number
  breaks: number
  escapes: {
    workflow: string
    run: number
    url: string
    sha: string
    at: string
    jobs: string[]
    tests: string[]
    reason: string
    suspects: CiEscapeSuspect[]
    fixed?: string
    fixed_after_s?: number
  }[]
  reasons: [string, number][]
  truncated: boolean
  runs_counted: number
  runs_listed: number
}

export interface CiTimes {
  repo: string
  days: number
  runs: CiRunTimes[]
  trends: {
    workflow: string
    group: string
    runs: number
    uneven: number
    saving_median_s: number
    slowest: [string, number]
    slow_setup: number
    example: string
  }[]
}

/** `GET /api/ci/flaky`: tests that failed and then passed on a re-run of the same commit. */
export interface CiFlaky {
  repo: string
  since: string
  /** Runs that failed and then passed on a re-run. */
  runs: number
  /** Of those, the ones whose failed jobs' logs were read. */
  read: number
  tests: {
    test: string
    times: number
    jobs: string[]
    last: string
    url: string
  }[]
  /** Jobs that failed and passed on a re-run without a test named in their log: [job, times]. */
  jobs: [string, number][]
}

/** `GET /api/ci/quarantined`: tests the default branch quarantines. */
export interface Quarantined {
  tests: {
    test: string
    owner: string
    issue?: string
    since?: string
    why?: string
  }[]
  /** Where they were read from (`origin/main`), or why nothing could be. */
  from: string
}

export interface CiFinding {
  rule: string
  file: string
  /** 0 when it isn't about one line. */
  line: number
  about: string
  text: string
}

/** Gaps in the workflow files: `gm ci check`. */
export interface CiCheck {
  workflows: number
  files: number
  checked: number
  /** Files only the jobs that run for every change check. */
  only_general?: { files: number; jobs: string[]; folders: [string, number][] }
  findings: CiFinding[]
  allowed: [CiFinding, string][]
  not_checked: string[]
  notes: string[]
  error: string | null
}
