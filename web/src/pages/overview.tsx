import { Link } from "react-router"
import type { ReactNode } from "react"
import {
  ArrowRightIcon,
  BellRingIcon,
  BookCheckIcon,
  BoxesIcon,
  FootprintsIcon,
  GitBranchIcon,
  GitMergeIcon,
  GitPullRequestIcon,
  MessageSquareTextIcon,
  SkullIcon,
  TerminalSquareIcon,
  type LucideIcon,
} from "lucide-react"

import { useAttention, useAttentionError } from "@/api/use-attention"
import { LoadError } from "@/components/app/load-error"

import { sortJobs, sortNodes, useHub } from "@/api/store"
import { Mono, Page, PageHeader, SectionTitle } from "@/components/app/page"
import { ProjectsList } from "@/components/app/projects"
import {
  DiskBar,
  JobStatusIcon,
  NodeKindIcon,
  StatusDot,
  UsageSpark,
  JobCommand,
} from "@/components/app/status"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"
import { duration, mem, num, timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"

type Tone = "ok" | "warn" | "bad" | "info"

const TONE: Record<Tone, string> = {
  ok: "text-foreground",
  info: "text-foreground",
  warn: "text-amber-600 dark:text-amber-400",
  bad: "text-red-600 dark:text-red-400",
}

/** One "needs attention" number. The whole card links to the view that lists those items. */
function AttentionCard({
  to,
  label,
  icon: Icon,
  value,
  tone,
  hint,
  missing = "computing…",
}: {
  to: string
  label: string
  icon: LucideIcon
  value: ReactNode | null
  tone: Tone
  hint: ReactNode
  /** Said in place of the hint while there is no value. */
  missing?: string
}) {
  return (
    <Link
      to={to}
      className="group flex flex-col gap-1 rounded-xl border bg-card p-4 outline-hidden transition-colors hover:border-foreground/25 focus-visible:ring-2 focus-visible:ring-ring"
    >
      <div className="flex items-center justify-between text-xs font-medium text-muted-foreground">
        {label}
        <Icon className="size-3.5 group-hover:text-foreground" />
      </div>
      <div
        className={cn(
          "text-2xl font-semibold tracking-tight tabular-nums",
          value === null ? "text-muted-foreground/50" : TONE[tone]
        )}
      >
        {value ?? "—"}
      </div>
      <div className="truncate text-xs text-muted-foreground">
        {value === null ? missing : hint}
      </div>
    </Link>
  )
}

function plural(n: number, one: string, many = one + "s") {
  return `${num(n)} ${n === 1 ? one : many}`
}

function Attention() {
  const a = useAttention()
  const { error, retry } = useAttentionError()
  /** Why a count isn't there: the request failed, it's being computed, or there is none. */
  const missing = (part: string) =>
    !a
      ? error
        ? "not loaded"
        : "computing…"
      : (a.pending?.includes(part) ?? true)
        ? "computing…"
        : "not available"
  const now = useNow(30000)
  const c = a?.conflicts
  const p = a?.pulls
  const w = a?.worktrees
  const ctx = a?.context
  const d = a?.deps
  const dead = a?.dead_code
  const cm = a?.comments
  const last = a?.watches.last
  const fx = a?.effects
  return (
    <div className="flex flex-col gap-3">
      {error && !a && (
        <LoadError what="the counts" error={error} onRetry={retry} />
      )}
      <SectionTitle>Work</SectionTitle>
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <AttentionCard
          to="/conflicts"
          label="Likely conflicts"
          missing={missing("conflicts")}
          icon={GitMergeIcon}
          value={c ? num(c.high) : null}
          tone={c?.high || c?.breaks || c?.twins ? "warn" : "ok"}
          hint={
            c
              ? [
                  c.breaks || c.twins
                    ? plural((c.breaks ?? 0) + (c.twins ?? 0), "break")
                    : "",
                  `${plural(c.rebase, "needs", "need")} a rebase`,
                  plural(c.hotspots, "hotspot"),
                ]
                  .filter(Boolean)
                  .join(" · ")
              : ""
          }
        />
        <AttentionCard
          to="/pulls"
          label="Failing PR checks"
          missing={missing("pulls")}
          icon={GitPullRequestIcon}
          value={
            p ? num(p.failing) : a && !a.pending?.includes("pulls") ? "—" : null
          }
          tone={p?.failing ? "bad" : "ok"}
          hint={
            p
              ? `${num(p.open)} open · ${num(p.changes_requested)} changes requested`
              : "GitHub not connected"
          }
        />
        <AttentionCard
          to={w?.merged ? "/worktrees?filter=merged" : "/worktrees"}
          label="Worktrees"
          missing={missing("worktrees")}
          icon={GitBranchIcon}
          value={w ? num(w.total) : null}
          tone="info"
          hint={
            w
              ? `${num(w.active)} active now · ${num(w.merged)} merged, can go`
              : ""
          }
        />
        <AttentionCard
          to="/watches"
          label="Watches"
          missing={missing("watches")}
          icon={BellRingIcon}
          value={a ? num(a.watches.active) : null}
          tone="info"
          hint={
            last
              ? `Last: ${last.title} · ${timeAgo(last.at, now)}`
              : a?.watches.active
                ? "Nothing fired yet"
                : "Get woken when a PR merges or CI fails"
          }
        />
      </div>
      <div className="mt-2 grid gap-x-4 gap-y-5 lg:grid-cols-5">
        <div className="flex flex-col gap-3 lg:col-span-2">
          <SectionTitle>Agents</SectionTitle>
          <div className="grid grid-cols-2 gap-4">
            <AttentionCard
              to="/context"
              label="Agent context"
              missing={missing("context")}
              icon={BookCheckIcon}
              value={
                ctx ? (
                  <>
                    {ctx.score}
                    <span className="text-base font-normal text-muted-foreground">
                      {" "}
                      / 100
                    </span>
                  </>
                ) : a ? (
                  "—"
                ) : null
              }
              tone={
                !ctx
                  ? "info"
                  : ctx.score >= 75
                    ? "ok"
                    : ctx.score >= 50
                      ? "warn"
                      : "bad"
              }
              hint={
                ctx
                  ? `${num(ctx.stale + ctx.inconsistent)} stale or inconsistent · ${num(ctx.tokens)} tokens`
                  : "Open to score it"
              }
            />
            <AttentionCard
              to="/effects"
              label="Left behind"
              missing={missing("effects")}
              icon={FootprintsIcon}
              value={fx ? num(fx.leftovers) : a ? "—" : null}
              tone={fx?.leftovers ? "warn" : "ok"}
              hint={
                fx
                  ? fx.open
                    ? `still running · ${num(fx.open - fx.leftovers)} lasting`
                    : "Agents left nothing outside the repo"
                  : ""
              }
            />
          </div>
        </div>
        <div className="flex flex-col gap-3 lg:col-span-3">
          <SectionTitle>Code and health</SectionTitle>
          <div className="grid grid-cols-2 gap-4 lg:grid-cols-3">
            <AttentionCard
              to="/dependencies?filter=vulnerable"
              label="Vulnerable packages"
              missing={missing("deps")}
              icon={BoxesIcon}
              value={d ? num(d.vulnerable) : null}
              tone={d?.vulnerable ? "bad" : "ok"}
              hint={
                d
                  ? `${plural(d.license_errors, "license error")} · ${num(d.deprecated)} deprecated`
                  : ""
              }
            />
            <AttentionCard
              to="/dead-code"
              label="Dead code"
              missing={missing("dead_code")}
              icon={SkullIcon}
              value={dead ? num(dead.symbols + dead.files) : null}
              tone="info"
              hint={
                dead
                  ? `${plural(dead.symbols, "symbol")} · ${plural(dead.files, "file")} · ${num(dead.lines)} lines`
                  : ""
              }
            />
            <AttentionCard
              to="/comments"
              label="TODO / FIXME"
              missing={missing("comments")}
              icon={MessageSquareTextIcon}
              value={cm ? num(cm.todo) : null}
              tone="info"
              hint={
                cm
                  ? `${num(cm.commented_out)} commented-out blocks · ${num(cm.suppressions)} suppressions`
                  : ""
              }
            />
          </div>
        </div>
      </div>
    </div>
  )
}

export function OverviewPage() {
  const nodesMap = useHub((s) => s.nodes)
  const jobsMap = useHub((s) => s.jobs)
  const hasProjects = useHub((s) => s.hub?.projects !== undefined)
  const now = useNow(5000)

  const nodes = sortNodes(nodesMap)
  const jobs = sortJobs(jobsMap)

  return (
    <Page>
      <PageHeader
        title="Home"
        actions={
          <Button size="sm" variant="outline" render={<Link to="/jobs" />}>
            <TerminalSquareIcon /> Run a job
          </Button>
        }
      />

      <Attention />

      <div className="grid gap-6 xl:grid-cols-3">
        {/* Nodes */}
        <div className="flex flex-col gap-3 xl:col-span-2">
          <SectionTitle
            right={
              <Button variant="ghost" size="sm" render={<Link to="/nodes" />}>
                All nodes <ArrowRightIcon />
              </Button>
            }
          >
            Machines
          </SectionTitle>
          {nodes.length === 0 ? (
            <Card className="border-dashed">
              <CardContent className="py-8 text-center text-sm text-muted-foreground">
                No nodes yet. Join one with{" "}
                <Mono>gm node --hub … --token …</Mono>
              </CardContent>
            </Card>
          ) : (
            <div className="grid gap-3 sm:grid-cols-2">
              {nodes.slice(0, 6).map((n) => (
                <Link
                  key={n.id}
                  to={`/nodes#${n.id}`}
                  className={cn(
                    "group flex flex-col gap-3 rounded-xl border bg-card p-4 transition-colors hover:border-foreground/25",
                    n.status === "offline" && "opacity-60"
                  )}
                >
                  <div className="flex items-center gap-3">
                    <div className="flex size-9 items-center justify-center rounded-lg bg-muted text-foreground">
                      <NodeKindIcon kind={n.kind} className="size-[18px]" />
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2 font-medium">
                        {n.name}
                        <StatusDot
                          label={n.status}
                          tone={n.status === "online" ? "success" : "muted"}
                          pulse={n.status === "online"}
                        />
                      </div>
                      <div className="truncate text-xs text-muted-foreground">
                        {n.os} · {n.arch} · {n.cpus} cores
                      </div>
                    </div>
                    {n.running_jobs > 0 && (
                      <Badge variant="secondary" className="font-mono">
                        {n.running_jobs} running
                      </Badge>
                    )}
                  </div>
                  {n.status === "online" ? (
                    <div className="grid grid-cols-2 gap-3">
                      <UsageSpark
                        label="CPU"
                        value={n.cpu_usage}
                        history={n.cpu_history}
                      />
                      <UsageSpark
                        label="Memory"
                        value={
                          (n.mem_used_mb / Math.max(1, n.mem_total_mb)) * 100
                        }
                        history={n.mem_history}
                        detail={`${mem(n.mem_used_mb)} / ${mem(n.mem_total_mb)}`}
                      />
                      <DiskBar node={n} className="col-span-2" />
                    </div>
                  ) : (
                    <div className="text-xs text-muted-foreground">
                      Last seen {timeAgo(n.last_seen, now)}
                    </div>
                  )}
                </Link>
              ))}
            </div>
          )}
        </div>

        {/* Jobs */}
        <div className="flex flex-col gap-3">
          <SectionTitle
            right={
              <Button variant="ghost" size="sm" render={<Link to="/jobs" />}>
                All jobs <ArrowRightIcon />
              </Button>
            }
          >
            Recent jobs
          </SectionTitle>
          <Card className="py-0">
            <CardContent className="divide-y p-0">
              {jobs.length === 0 && (
                <div className="p-6 text-center text-sm text-muted-foreground">
                  No jobs yet.
                </div>
              )}
              {jobs.slice(0, 7).map((j) => (
                <Link
                  key={j.id}
                  to={`/jobs/${j.id}`}
                  className="flex items-center gap-3 px-4 py-2.5 transition-colors hover:bg-muted/50"
                >
                  <JobStatusIcon status={j.status} />
                  <div className="min-w-0 flex-1">
                    <div className="truncate font-mono text-[13px]">
                      <JobCommand command={j.command} />
                    </div>
                    <div className="truncate text-xs text-muted-foreground">
                      {j.node_name} · {timeAgo(j.created_at, now)}
                    </div>
                  </div>
                  <span className="font-mono text-xs text-muted-foreground tabular-nums">
                    {j.started_at
                      ? duration((j.finished_at ?? now) - j.started_at)
                      : ""}
                  </span>
                </Link>
              ))}
            </CardContent>
          </Card>
        </div>
      </div>

      {/* Last: it appears once the hub answers, so it mustn't push anything down. */}
      {hasProjects && (
        <div className="flex flex-col gap-3">
          <SectionTitle>Projects</SectionTitle>
          <ProjectsList />
        </div>
      )}
    </Page>
  )
}
