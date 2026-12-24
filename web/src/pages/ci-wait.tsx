import { useState } from "react"
import { useSearchParams } from "react-router"
import { ArrowUpRightIcon, Loader2Icon, TimerIcon } from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type { CiReport, CiRunTimes } from "@/api/types"
import { useApi } from "@/api/use-api"
import {
  DocsLink,
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import { LoadError } from "@/components/app/load-error"
import { Badge } from "@/components/ui/badge"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { num } from "@/lib/format"
import { Pressable } from "@/components/ui/pressable"

const PERIODS = [7, 14, 30, 90]

/** Seconds as "45 s", "12 min" or "3.4 h". */
function secs(s: number): string {
  if (s < 60) return `${s} s`
  if (s < 3600) return `${Math.round(s / 60)} min`
  return `${(s / 3600).toFixed(1)} h`
}

export function CiWaitPage() {
  const projectId = useHub(currentProjectId)
  const [params, setParams] = useSearchParams()
  const days = Number(params.get("days")) || 30
  const res = useApi(() => api.ciReport(days, projectId), [projectId, days])
  const r = res.data?.report

  return (
    <Page>
      <PageHeader
        title="CI wait"
        actions={
          <>
            <Tabs
              value={String(days)}
              onValueChange={(v) => {
                const next = new URLSearchParams(params)
                next.set("days", String(v))
                setParams(next, { replace: true })
              }}
            >
              <TabsList>
                {PERIODS.map((d) => (
                  <TabsTrigger key={d} value={String(d)}>
                    {d} days
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
            <DocsLink path="reference/cli.md#gm-ci-report">Docs</DocsLink>
          </>
        }
      />
      {!r ? (
        res.error ? (
          <EmptyState icon={TimerIcon} title="Couldn't read GitHub Actions">
            {res.error}
          </EmptyState>
        ) : (
          <div className="flex items-center gap-2 text-sm text-muted-foreground">
            <Loader2Icon className="size-4 animate-spin" /> Reading the period's
            pull requests and runs from GitHub. A busy repository takes up to a
            minute the first time.
          </div>
        )
      ) : r.prs === 0 ? (
        <EmptyState icon={TimerIcon} title="No pull requests merged">
          None merged in {r.repo} since {r.since}.
        </EmptyState>
      ) : (
        <Report r={r} />
      )}
      {/* Read alongside the report, not after it: each takes a while on a busy repository. */}
      <RunTimes days={Math.min(days, 60)} projectId={projectId} />
      <Gaps projectId={projectId} />
      <Escapes days={Math.min(days, 60)} projectId={projectId} />
      <Flaky days={Math.min(days, 90)} projectId={projectId} />
    </Page>
  )
}

function Report({ r }: { r: CiReport }) {
  return (
    <div className="flex flex-col gap-7">
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-3 xl:grid-cols-5">
        <Stat
          label="Waiting on CI per PR"
          tone="primary"
          value={secs(r.wait_median_s)}
          hint={`median; 90th percentile ${secs(r.wait_p90_s)}; ${secs(r.wait_total_s)} in all`}
        />
        <Stat
          label="PRs merged"
          value={num(r.prs)}
          hint={`since ${r.since}; median ${r.runs_per_pr_median} runs each`}
        />
        <Stat
          label="Had a failed run"
          tone={r.prs_with_failure ? "warning" : "default"}
          value={num(r.prs_with_failure)}
          hint={`of ${num(r.prs)} PRs, before merging`}
        />
        <Stat
          label="Failed, then passed on a re-run"
          tone={r.passed_on_rerun ? "warning" : "default"}
          value={num(r.passed_on_rerun)}
          hint={`runs of the same commit; ${r.merged_while_running} PRs merged while checks ran, ${r.merged_while_red} after one failed`}
        />
        <Stat
          label="Took in the moved base"
          value={num(r.prs_updated_from_base)}
          hint={`PRs that merged or rebased onto it while waiting, starting ${num(r.runs_after_base_updates)} more runs; the base moved a median ${r.base_moves_median} times per PR`}
        />
      </div>
      {r.no_runner > 0 && (
        <p className="text-sm text-muted-foreground">
          No runner picked up a job in {num(r.no_runner)} runs (
          {r.no_runner_labels.map(([l, n]) => `${l} ${n}×`).join(", ")}). GitHub
          marks them failed; they aren't counted as failures here.
        </p>
      )}
      {(r.truncated || r.unread > 0 || r.prs_without_runs > 0) && (
        <div className="text-xs text-muted-foreground">
          {r.truncated &&
            `Partial: ${num(r.runs_listed)} of ${num(r.runs_counted)} runs read, so some PRs may be missing runs. `}
          {r.prs_without_runs > 0 &&
            `No runs found for ${num(r.prs_without_runs)} PRs: their wait is unknown and left out of the medians. `}
          {r.unread > 0 &&
            `${num(r.unread)} runs' ends, jobs or earlier attempts weren't read, past the limit of GitHub calls: they count as done by the merge, as failed if GitHub says so, and not as flaky.`}
        </div>
      )}

      <section className="flex flex-col gap-3">
        <SectionTitle>Longest waits</SectionTitle>
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Pull request</TableHead>
              <TableHead>Author</TableHead>
              <TableHead className="text-right">On CI</TableHead>
              <TableHead className="text-right">Open</TableHead>
              <TableHead className="text-right">Runs</TableHead>
              <TableHead className="text-right">Failed</TableHead>
              <TableHead className="text-right">Re-run</TableHead>
              <TableHead className="text-right">Base moved</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {r.pulls.slice(0, 15).map((p) => (
              <TableRow key={p.number}>
                <TableCell className="max-w-[520px]">
                  <div className="flex min-w-0 items-center gap-2">
                    <a
                      href={p.url}
                      target="_blank"
                      rel="noreferrer"
                      className="inline-flex min-w-0 items-center gap-1 hover:underline"
                    >
                      <Mono className="shrink-0 text-muted-foreground">
                        #{p.number}
                      </Mono>{" "}
                      <span className="truncate">{p.title}</span>
                      <ArrowUpRightIcon className="size-3 shrink-0 text-muted-foreground" />
                    </a>
                    {(p.merged_while_running || p.merged_while_red) && (
                      <Badge variant="outline" className="shrink-0">
                        {p.merged_while_running
                          ? "merged while running"
                          : "merged after a failure"}
                      </Badge>
                    )}
                  </div>
                </TableCell>
                <TableCell className="text-muted-foreground">
                  {p.author}
                </TableCell>
                <TableCell className="text-right tabular-nums">
                  {p.wait_s === null ? "unknown" : secs(p.wait_s)}
                </TableCell>
                <TableCell className="text-right text-muted-foreground tabular-nums">
                  {secs(p.open_s)}
                </TableCell>
                <TableCell className="text-right tabular-nums">
                  {p.runs ?? "unknown"}
                </TableCell>
                <TableCell className="text-right tabular-nums">
                  {p.failed_runs || ""}
                </TableCell>
                <TableCell className="text-right tabular-nums">
                  {p.reruns || ""}
                </TableCell>
                <TableCell className="text-right text-muted-foreground tabular-nums">
                  {p.base_moves || ""}
                  {p.base_updates > 0 && `, taken in ${p.base_updates}×`}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </section>

      <div className="grid gap-7 xl:grid-cols-2">
        <section className="flex flex-col gap-3">
          <SectionTitle>By author</SectionTitle>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Author</TableHead>
                <TableHead className="text-right">PRs</TableHead>
                <TableHead className="text-right">Median wait</TableHead>
                <TableHead className="text-right">Runs</TableHead>
                <TableHead className="text-right">With a failure</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {r.by_author.map((a) => (
                <TableRow key={a.author + a.kind}>
                  <TableCell>
                    {a.author}
                    {a.kind !== "person" && (
                      <Badge variant="secondary" className="ml-2">
                        {a.kind}
                      </Badge>
                    )}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {a.prs}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {secs(a.wait_median_s)}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {a.runs}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {a.prs_with_failure || ""}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </section>

        <section className="flex flex-col gap-3">
          <SectionTitle>Workflows</SectionTitle>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Workflow</TableHead>
                <TableHead className="text-right">Runs</TableHead>
                <TableHead className="text-right">Failed</TableHead>
                <TableHead className="text-right">Median</TableHead>
                <TableHead className="text-right">Flaky</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {r.workflows.map((w) => (
                <TableRow key={w.workflow}>
                  <TableCell className="max-w-[280px] truncate">
                    {w.workflow}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {num(w.runs)}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {w.failed || ""}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {secs(w.duration_median_s)}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {w.passed_on_rerun || ""}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </section>
      </div>

      {r.slowest.length > 0 && (
        <section className="flex flex-col gap-3">
          <SectionTitle>What the slowest PR runs waited on</SectionTitle>
          <div className="flex flex-col gap-2">
            {r.slowest.map((s) => (
              <a
                key={s.url}
                href={s.url}
                target="_blank"
                rel="noreferrer"
                className="flex flex-col gap-1 rounded-lg border bg-card px-4 py-3 text-sm hover:bg-muted/40"
              >
                <div className="flex flex-wrap items-baseline gap-x-2">
                  <span className="font-medium">{s.workflow}</span>
                  <span className="text-muted-foreground tabular-nums">
                    {secs(s.duration_s)}
                  </span>
                  <span>
                    waited on <Mono>{s.job}</Mono>: {secs(s.job_s)},{" "}
                    {secs(s.job_setup_s)} of it setup
                  </span>
                </div>
                {s.path.length > 1 && (
                  <div className="truncate text-xs text-muted-foreground">
                    {s.path.join(" → ")}
                  </div>
                )}
              </a>
            ))}
          </div>
        </section>
      )}
    </div>
  )
}

/** Where the slowest runs' time went, job by job, and shards that finish far apart (`/api/ci/times`). */
function RunTimes({
  days,
  projectId,
}: {
  days: number
  projectId: string | null
}) {
  const res = useApi(() => api.ciTimes(days, projectId), [projectId, days])
  const t = res.data?.times
  const [open, setOpen] = useState<number | null>(null)
  if (!t) {
    return res.error ? (
      <LoadError
        className="mt-7"
        what="the slowest runs"
        error={res.error}
        onRetry={res.reload}
      />
    ) : (
      <div className="mt-7 flex items-center gap-2 text-sm text-muted-foreground">
        <Loader2Icon className="size-4 animate-spin" /> Reading the slowest
        runs' jobs.
      </div>
    )
  }
  if (t.runs.length === 0) return null
  return (
    <div className="mt-7 flex flex-col gap-7">
      {t.trends.length > 0 && (
        <section className="flex flex-col gap-3">
          <SectionTitle>Shards</SectionTitle>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Job</TableHead>
                <TableHead className="text-right">Uneven</TableHead>
                <TableHead className="text-right">Even split saves</TableHead>
                <TableHead>Slowest most often</TableHead>
                <TableHead className="text-right">Slow setup</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {t.trends.map((g) => (
                <TableRow key={g.workflow + g.group}>
                  <TableCell className="max-w-[420px]">
                    <a
                      href={g.example}
                      target="_blank"
                      rel="noreferrer"
                      className="inline-flex items-center gap-1 truncate hover:underline"
                    >
                      <span className="text-muted-foreground">
                        {g.workflow}
                      </span>{" "}
                      <Mono className="truncate">{g.group}</Mono>
                      <ArrowUpRightIcon className="size-3 shrink-0 text-muted-foreground" />
                    </a>
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {g.uneven} of {g.runs} runs
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {g.uneven ? secs(g.saving_median_s) : ""}
                  </TableCell>
                  <TableCell className="max-w-[320px] truncate text-muted-foreground">
                    {g.uneven
                      ? `${g.slowest[0]} (${g.slowest[1]} of ${g.runs})`
                      : ""}
                  </TableCell>
                  <TableCell className="text-right text-muted-foreground tabular-nums">
                    {g.slow_setup ? `${g.slow_setup} of ${g.runs} runs` : ""}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </section>
      )}
      <section className="flex flex-col gap-3">
        <SectionTitle>Where the slowest runs' time went</SectionTitle>
        <div className="flex flex-col gap-2">
          {t.runs.map((r) => (
            <div key={r.id} className="rounded-lg border bg-card text-sm">
              <Pressable
                onClick={() => setOpen(open === r.id ? null : r.id)}
                className="flex w-full flex-wrap items-baseline gap-x-2 px-4 py-3 text-left hover:bg-muted/40"
              >
                <span className="font-medium">{r.workflow}</span>
                <span className="text-muted-foreground tabular-nums">
                  {secs(r.duration_s)}
                </span>
                <span className="truncate text-muted-foreground">
                  {r.path.join(" → ")}
                </span>
              </Pressable>
              {open === r.id && <Jobs r={r} />}
            </div>
          ))}
        </div>
      </section>
    </div>
  )
}

/** A Go test's package path is long and the same on every line: keep its last part. */
function shortTest(t: string) {
  const m = t.match(/^(?:[\w.-]+\/)+([\w.-]+\.Test\S*.*)$/)
  return m ? m[1] : t
}

const REASONS: Record<string, string> = {
  not_run: "didn't run on the PR",
  stale: "ran on an older commit",
  job_not_run: "job didn't run on the PR",
  merged_red: "merged red",
  merge_skew: "base moved before merge",
  passed: "passed on the PR",
  several: "several PRs",
  direct_push: "pushed directly",
}

const RULES: Record<string, string> = {
  "unchecked-files": "no job checks it",
  "dead-filter": "matches nothing",
  "negated-filter": "adds files",
  injection: "runs untrusted text",
  "never-runs": "never runs",
  "weak-gate": "passes on a failure",
  "missing-tool": "tool not installed",
}

/** What the workflow files themselves get wrong, before it lets something through. */
function Gaps({ projectId }: { projectId: string | null }) {
  const res = useApi(() => api.ciCheck(projectId), [projectId])
  const c = res.data?.check
  if (!c) {
    return res.error ? (
      <LoadError
        className="mt-7"
        what="the workflow files"
        error={res.error}
        onRetry={res.reload}
      />
    ) : null
  }
  const notes = [
    ...c.not_checked.map((n) => `Not checked: ${n}`),
    ...c.allowed.map(
      ([f, why]) => `Accepted: ${f.rule} in ${f.file} (${f.about}): ${why}`
    ),
    ...c.notes,
  ]
  return (
    <section className="mt-7 flex flex-col gap-3">
      <SectionTitle>Gaps in the workflows</SectionTitle>
      <p className="text-sm text-muted-foreground">
        {c.error
          ? `Not checked: ${c.error}.`
          : `${num(c.checked)} of ${num(c.files)} source files start a job that checks them. ${c.findings.length === 0 ? "Nothing to fix" : `${num(c.findings.length)} to fix`} in ${num(c.workflows)} workflow${c.workflows === 1 ? "" : "s"}.`}
      </p>
      {c.only_general && (
        <p className="text-sm text-muted-foreground">
          {num(c.only_general.files)} of them only by the jobs that run for
          every change ({c.only_general.jobs.slice(0, 5).join(", ")}
          {c.only_general.jobs.length > 5 ? ", …" : ""}), since no filter names
          them:{" "}
          {c.only_general.folders
            .slice(0, 5)
            .map(([d, n]) => `${d || "top folder"} (${n})`)
            .join(", ")}
          {c.only_general.folders.length > 5 ? ", …" : ""}.
        </p>
      )}
      {c.findings.length > 0 && (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Where</TableHead>
              <TableHead>What</TableHead>
              <TableHead>Why it matters</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {c.findings.map((f) => (
              <TableRow
                key={`${f.rule}:${f.file}:${f.line}:${f.about}`}
                className="align-top"
              >
                <TableCell className="max-w-[260px] min-w-[180px] break-words whitespace-normal">
                  <Mono className="text-xs">
                    {f.file.replace(".github/workflows/", "")}
                    {f.line > 0 ? `:${f.line}` : ""}
                  </Mono>
                </TableCell>
                <TableCell className="whitespace-nowrap">
                  {RULES[f.rule] ?? f.rule}
                </TableCell>
                <TableCell className="whitespace-normal text-muted-foreground">
                  {f.text}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
      {notes.length > 0 && (
        <ul className="flex flex-col gap-1 text-xs text-muted-foreground">
          {notes.map((n) => (
            <li key={n}>{n}</li>
          ))}
        </ul>
      )}
    </section>
  )
}

function Escapes({
  days,
  projectId,
}: {
  days: number
  projectId: string | null
}) {
  const res = useApi(() => api.ciEscapes(days, projectId), [projectId, days])
  const e = res.data?.escapes
  if (!e) {
    return res.error ? (
      <LoadError
        className="mt-7"
        what="failures on the default branch"
        error={res.error}
        onRetry={res.reload}
      />
    ) : (
      <div className="mt-7 flex items-center gap-2 text-sm text-muted-foreground">
        <Loader2Icon className="size-4 animate-spin" /> Reading failures on the
        default branch.
      </div>
    )
  }
  return (
    <section className="mt-7 flex flex-col gap-3">
      <SectionTitle>Escapes on {e.base}</SectionTitle>
      <p className="text-sm text-muted-foreground">
        {e.breaks === 0
          ? `No workflow went from green to red in ${num(e.push_runs)} pushes since ${e.since}.`
          : `A workflow went from green to red ${e.breaks} times in ${num(e.push_runs)} pushes since ${e.since}: ${e.reasons.map(([r, n]) => `${n} ${REASONS[r] ?? r}`).join(", ")}.`}
      </p>
      {e.no_runner_runs > 0 && (
        <p className="text-xs text-muted-foreground">
          {num(e.no_runner_runs)} pushes had a job no runner picked up. They
          count as neither green nor red.
        </p>
      )}
      {e.truncated && (
        <p className="text-xs text-muted-foreground">
          Partial: {num(e.runs_listed)} of {num(e.runs_counted)} push runs read,
          so breaks may be missing.
        </p>
      )}
      {e.escapes.length > 0 && (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>When</TableHead>
              <TableHead>Failed</TableHead>
              <TableHead>Pull request</TableHead>
              <TableHead>Why the PR missed it</TableHead>
              <TableHead className="text-right">Red for</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {e.escapes.map((x) => (
              <TableRow key={x.run} className="align-top">
                <TableCell className="whitespace-nowrap text-muted-foreground tabular-nums">
                  {x.at}
                </TableCell>
                <TableCell className="max-w-[300px]">
                  <a
                    href={x.url}
                    target="_blank"
                    rel="noreferrer"
                    className="inline-flex max-w-full items-center gap-1 hover:underline"
                  >
                    <span className="truncate">
                      {x.workflow} · {x.jobs.join(", ")}
                    </span>
                    <ArrowUpRightIcon className="size-3 shrink-0 text-muted-foreground" />
                  </a>
                  {x.tests.slice(0, 3).map((t) => (
                    <span key={t} className="block truncate" title={t}>
                      <Mono className="text-xs text-muted-foreground">
                        {shortTest(t)}
                      </Mono>
                    </span>
                  ))}
                </TableCell>
                <TableCell className="max-w-[240px]">
                  {x.suspects.length === 0 ? (
                    <span className="text-muted-foreground">none</span>
                  ) : (
                    x.suspects.map((p) => (
                      <a
                        key={p.number}
                        href={p.url}
                        target="_blank"
                        rel="noreferrer"
                        className="block truncate hover:underline"
                        title={p.title}
                      >
                        <Mono className="text-muted-foreground">
                          #{p.number}
                        </Mono>{" "}
                        {p.title}
                      </a>
                    ))
                  )}
                </TableCell>
                <TableCell className="min-w-[260px] whitespace-normal">
                  <Badge variant="outline">
                    {REASONS[x.reason] ?? x.reason}
                  </Badge>
                  {x.suspects.length === 1 && (
                    <div className="mt-1 text-xs text-muted-foreground">
                      {x.suspects[0].why}
                    </div>
                  )}
                  {x.suspects
                    .filter((p) => p.verified)
                    .map((p) => (
                      <div key={p.number} className="mt-1 text-xs">
                        {p.verified}
                      </div>
                    ))}
                </TableCell>
                <TableCell className="text-right whitespace-nowrap tabular-nums">
                  {x.fixed_after_s === undefined
                    ? "still red"
                    : x.fixed_after_s < 60
                      ? "—"
                      : secs(x.fixed_after_s)}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
    </section>
  )
}

function Jobs({ r }: { r: CiRunTimes }) {
  return (
    <div className="border-t px-4 py-3">
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Job</TableHead>
            <TableHead className="text-right">Total</TableHead>
            <TableHead className="text-right">Queued</TableHead>
            <TableHead className="text-right">Setup</TableHead>
            <TableHead className="text-right">Tests</TableHead>
            <TableHead className="text-right">Other</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {r.jobs.slice(0, 40).map((j) => (
            <TableRow key={j.name}>
              <TableCell className="max-w-[420px] truncate">
                {j.name}
                {j.on_path && (
                  <Badge variant="secondary" className="ml-2">
                    waited on
                  </Badge>
                )}
              </TableCell>
              <TableCell className="text-right tabular-nums">
                {secs(j.total_s)}
              </TableCell>
              <TableCell className="text-right text-muted-foreground tabular-nums">
                {secs(j.queued_s)}
              </TableCell>
              <TableCell className="text-right tabular-nums">
                {secs(j.setup_s)}
              </TableCell>
              <TableCell className="text-right tabular-nums">
                {secs(j.test_s)}
              </TableCell>
              <TableCell className="text-right text-muted-foreground tabular-nums">
                {secs(j.other_s)}
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
      {r.shards
        .filter((g) => g.saving_s >= 60 || g.slow_setup)
        .map((g) => (
          <div key={g.group} className="mt-3 text-muted-foreground">
            <Mono>{g.group}</Mono>: the slowest shard took {secs(g.max_s)}, the
            mean {secs(g.mean_s)}.
            {g.saving_s >= 60 &&
              ` Split evenly by test time, the run would wait about ${secs(g.balanced_s)} on them.`}
            {g.slow_setup &&
              ` ${g.slow_setup[0]} took ${secs(g.slow_setup[1])} to set up, against ${secs(g.slow_setup[2])} for most shards: a cache miss or a slow runner, which a split doesn't fix.`}
          </div>
        ))}
      <a
        href={r.url}
        target="_blank"
        rel="noreferrer"
        className="mt-3 inline-flex items-center gap-1 text-muted-foreground hover:underline"
      >
        On GitHub <ArrowUpRightIcon className="size-3" />
      </a>
    </div>
  )
}

/** Tests that failed and passed on a re-run of the same commit, and what's quarantined. */
function Flaky({
  days,
  projectId,
}: {
  days: number
  projectId: string | null
}) {
  const res = useApi(() => api.ciFlaky(days, projectId), [projectId, days])
  const q = useApi(() => api.quarantined(projectId), [projectId])
  const f = res.data?.flaky
  return (
    <section className="mt-7 flex flex-col gap-3">
      <SectionTitle>Flaky tests</SectionTitle>
      {!f ? (
        res.error ? (
          <p className="text-xs text-muted-foreground">{res.error}</p>
        ) : (
          <div className="flex items-center gap-2 text-sm text-muted-foreground">
            <Loader2Icon className="size-4 animate-spin" /> Reading runs that
            passed on a re-run.
          </div>
        )
      ) : (
        <>
          <p className="text-sm text-muted-foreground">
            {f.runs === 0
              ? `No run since ${f.since} failed and then passed on a re-run.`
              : `${num(f.runs)} runs since ${f.since} failed and then passed on a re-run; the logs of ${num(f.read)} were read.`}
          </p>
          {f.tests.length > 0 && (
            <div className="overflow-x-auto rounded-xl border bg-card">
              <table className="w-full text-[13px]">
                <thead className="text-left text-xs text-muted-foreground">
                  <tr className="border-b">
                    <th className="px-4 py-2 font-normal">Test</th>
                    <th className="px-3 py-2 text-right font-normal">Times</th>
                    <th className="px-3 py-2 font-normal">Jobs</th>
                    <th className="px-4 py-2 font-normal">Last</th>
                  </tr>
                </thead>
                <tbody className="divide-y">
                  {f.tests.map((t) => (
                    <tr key={t.test}>
                      <td
                        className="w-full max-w-0 truncate px-4 py-2 font-mono text-[12px]"
                        title={t.test}
                      >
                        {t.test}
                      </td>
                      <td className="px-3 py-2 text-right font-mono">
                        {t.times}
                      </td>
                      <td
                        className="max-w-64 truncate px-3 py-2 text-xs text-muted-foreground"
                        title={t.jobs.join(", ")}
                      >
                        {t.jobs.join(", ")}
                      </td>
                      <td className="px-4 py-2 text-xs whitespace-nowrap">
                        <a
                          href={t.url}
                          target="_blank"
                          rel="noreferrer"
                          className="text-muted-foreground hover:text-foreground hover:underline"
                        >
                          {t.last}
                        </a>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {f.jobs.length > 0 && (
            <p className="text-xs text-muted-foreground">
              Jobs that passed on a re-run without naming a test:{" "}
              {f.jobs.map(([j, n]) => `${j} (${n}×)`).join(", ")}.
            </p>
          )}
        </>
      )}
      {q.data && (
        <p className="text-xs text-muted-foreground">
          {q.data.tests.length === 0
            ? `Nothing is quarantined on ${q.data.from}.`
            : `Quarantined on ${q.data.from}: `}
          {q.data.tests.map((t, i) => (
            <span key={t.test}>
              {i > 0 && ", "}
              <span className="font-mono">{t.test}</span> ({t.owner}
              {t.issue ? `, ${t.issue}` : ""})
            </span>
          ))}
          {q.data.tests.length > 0 && "."} When one of these fails, agents are
          told it's flaky or quarantined instead of being sent to fix it.
        </p>
      )}
    </section>
  )
}
