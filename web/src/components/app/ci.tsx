import { Link, useLocation } from "react-router"
import {
  CircleCheckIcon,
  CircleDashedIcon,
  CircleXIcon,
  ExternalLinkIcon,
  GitBranchIcon,
  LoaderCircleIcon,
  PlayCircleIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import { useApi } from "@/api/use-api"
import type { PipelineRun } from "@/api/types"
import { EmptyState, Mono } from "@/components/app/page"
import { GithubIcon } from "@/components/app/brand-icons"
import { Button } from "@/components/ui/button"
import { duration, timeAgo } from "@/lib/format"
import { useRefresh } from "@/lib/use-refresh"
import { cn } from "@/lib/utils"

/**
 * CI runs from the project's forge (GitHub Actions today). They are jobs too, just run
 * elsewhere, so they live on the Jobs page next to the jobs run on your own machines.
 */

export const ms = (iso: string) => Date.parse(iso) || 0

/** Runs of the current project's forge, from the hub's cached mirror (refreshed every minute). */
export function useCiRuns() {
  const projectId = useHub(currentProjectId)
  const tick = useRefresh()
  const res = useApi(() => api.forge(), [projectId, tick], {
    needsProject: true,
  })
  return {
    runs: res.data?.runs ?? [],
    repo: res.data?.repo ?? null,
    error: res.data?.error ?? res.error,
    loading: res.loading,
  }
}

export function RunIcon({
  r,
  className,
}: {
  r: PipelineRun
  className?: string
}) {
  const cls = cn("size-4 shrink-0", className)
  if (r.status !== "completed")
    return <LoaderCircleIcon className={cn(cls, "animate-spin text-warning")} />
  if (r.conclusion === "success")
    return <CircleCheckIcon className={cn(cls, "text-success")} />
  if (
    !r.no_runner &&
    (r.conclusion === "failure" || r.conclusion === "timed_out")
  )
    return <CircleXIcon className={cn(cls, "text-destructive")} />
  return <CircleDashedIcon className={cn(cls, "text-muted-foreground")} />
}

export function runState(r: PipelineRun) {
  return r.status === "completed"
    ? r.no_runner
      ? "no runner"
      : (r.conclusion ?? "done").replace("_", " ")
    : r.status.replace("_", " ")
}

/** Passed vs failed only: cancelled and skipped runs say nothing about health. */
export function ciHealth(runs: PipelineRun[]) {
  const done = runs.filter(
    (r) =>
      r.status === "completed" &&
      !r.no_runner &&
      ["success", "failure", "timed_out"].includes(r.conclusion ?? "")
  )
  const passed = done.filter((r) => r.conclusion === "success").length
  return {
    rate: done.length ? Math.round((passed / done.length) * 100) : null,
    passed,
    failed: done.length - passed,
    running: runs.filter((r) => r.status !== "completed").length,
  }
}

export function CiRunRow({
  r,
  active,
  now,
}: {
  r: PipelineRun
  active: boolean
  now: number
}) {
  const { search } = useLocation()
  return (
    <Link
      to={`/jobs/ci-${r.id}${search}`}
      className={cn(
        "mx-2 flex items-center gap-3 rounded-lg px-3 py-2 transition-colors hover:bg-muted/50",
        active && "bg-muted hover:bg-muted"
      )}
    >
      <RunIcon r={r} />
      <div className="min-w-0 flex-1">
        <div className="truncate text-[13px]">
          <span className="font-medium">{r.workflow}</span>
          {r.title !== r.workflow && (
            <span className="text-muted-foreground"> · {r.title}</span>
          )}
        </div>
        <div className="flex min-w-0 items-center gap-1 truncate text-xs text-muted-foreground">
          <GithubIcon className="size-3 shrink-0" />
          <span className="truncate">
            {r.branch} · {r.event} · {timeAgo(ms(r.started_at), now)}
          </span>
        </div>
      </div>
      <span className="font-mono text-xs text-muted-foreground tabular-nums">
        {r.status === "completed"
          ? duration(ms(r.updated_at) - ms(r.started_at))
          : ""}
      </span>
    </Link>
  )
}

export function CiRunDetail({
  r,
  runs,
  now,
}: {
  r: PipelineRun | undefined
  runs: PipelineRun[]
  now: number
}) {
  const { search } = useLocation()
  if (!r)
    return (
      <EmptyState icon={PlayCircleIcon} title="Run not found">
        It may be older than the latest runs the hub keeps.
      </EmptyState>
    )
  const running = r.status !== "completed"
  const end = running ? now : ms(r.updated_at)
  // The same workflow's recent runs: did it start failing, or has it always been red?
  const history = runs.filter((x) => x.workflow === r.workflow).slice(0, 12)
  return (
    <div className="flex h-full min-h-0 flex-col gap-4 overflow-auto rounded-xl border bg-card p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 items-start gap-3">
          <RunIcon r={r} className="mt-1 size-5" />
          <div className="min-w-0">
            <div className="text-lg font-semibold">{r.workflow}</div>
            {r.title !== r.workflow && (
              <div className="text-sm text-muted-foreground">{r.title}</div>
            )}
          </div>
        </div>
        <Button
          variant="outline"
          size="sm"
          render={<a href={r.url} target="_blank" rel="noreferrer" />}
        >
          Logs on GitHub <ExternalLinkIcon />
        </Button>
      </div>
      <div className="grid grid-cols-2 gap-2 text-xs md:grid-cols-4">
        {[
          ["Status", runState(r)],
          ["Duration", duration(end - ms(r.started_at))],
          ["Trigger", r.event],
          ["By", r.actor],
        ].map(([k, v]) => (
          <div key={k} className="rounded-lg bg-muted/50 px-3 py-2">
            <div className="text-muted-foreground">{k}</div>
            <div className="mt-0.5 truncate font-medium">{v}</div>
          </div>
        ))}
      </div>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
        <Link
          to={`/worktrees?q=${encodeURIComponent(r.branch)}`}
          className="flex items-center gap-1 hover:text-foreground"
        >
          <GitBranchIcon className="size-3.5" /> <Mono>{r.branch}</Mono>
        </Link>
        <Link
          to={`/pulls?q=${encodeURIComponent(r.branch)}`}
          className="hover:text-foreground"
        >
          Pull requests for this branch
        </Link>
        <span>
          <Mono>{r.sha}</Mono> · run #{r.number} · started{" "}
          {timeAgo(ms(r.started_at), now)}
        </span>
      </div>
      <div className="flex flex-col gap-2">
        <div className="text-xs font-medium text-muted-foreground">
          Recent runs of {r.workflow}
        </div>
        <div className="flex flex-col divide-y rounded-lg border">
          {history.map((x) => (
            <Link
              key={x.id}
              to={`/jobs/ci-${x.id}${search}`}
              className={cn(
                "flex items-center gap-3 px-3 py-2 text-xs hover:bg-muted/40",
                x.id === r.id && "bg-muted/60"
              )}
            >
              <RunIcon r={x} className="size-3.5" />
              <span className="min-w-0 flex-1 truncate">{x.title}</span>
              <Mono className="shrink-0 text-muted-foreground">{x.branch}</Mono>
              <span className="w-20 shrink-0 text-right text-muted-foreground">
                {timeAgo(ms(x.started_at), now)}
              </span>
            </Link>
          ))}
        </div>
      </div>
      <Workflows runs={runs} current={r.workflow} />
    </div>
  )
}

/** The latest run of each workflow: the pipeline's health at a glance. */
function Workflows({
  runs,
  current,
}: {
  runs: PipelineRun[]
  current: string
}) {
  const { search } = useLocation()
  const latest = new Map<string, PipelineRun>()
  for (const r of runs) if (!latest.has(r.workflow)) latest.set(r.workflow, r)
  return (
    <div className="flex flex-col gap-2">
      <div className="text-xs font-medium text-muted-foreground">
        Every workflow, latest run
      </div>
      <div className="flex flex-wrap gap-1.5">
        {[...latest.values()].map((r) => (
          <Link
            key={r.workflow}
            to={`/jobs/ci-${r.id}${search}`}
            className={cn(
              "flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs hover:bg-muted/50",
              r.workflow === current && "bg-muted"
            )}
          >
            <RunIcon r={r} className="size-3.5" /> {r.workflow}
          </Link>
        ))}
      </div>
    </div>
  )
}
