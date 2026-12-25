import { useMemo, useState } from "react"
import { Link, useSearchParams } from "react-router"
import {
  ConflictBadge,
  useConflictRisk,
  WatchButton,
} from "@/components/app/work"
import {
  ArrowDownIcon,
  ArrowUpIcon,
  ChevronRightIcon,
  ExternalLinkIcon,
  GitBranchIcon,
  GitMergeIcon,
  GitPullRequestIcon,
} from "lucide-react"

import { useHub } from "@/api/store"
import type { Worktree, WorktreeAgents, WorktreeLifecycle } from "@/api/types"
import {
  NewWorktreeButton,
  RemoveWorktreeButton,
  WorktreeActions,
  TemplateLine,
  Trash,
  useLifecycle,
} from "@/components/app/worktree-lifecycle"
import {
  agentWorking,
  useWorktreeAgents,
  WorktreeAgent,
} from "@/components/app/worktree-agent"
import { EmptyState, Mono, Page, PageHeader, Stat } from "@/components/app/page"
import { LoadError } from "@/components/app/load-error"
import { StatusDot } from "@/components/app/status"
import { Badge } from "@/components/ui/badge"
import { Input } from "@/components/ui/input"
import { num, timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"
import { WorktreeSnapshots } from "@/components/app/worktree-snapshots"
import { WorktreeHealth } from "@/components/app/worktree-health"
import { oneOf } from "@/lib/params"
import { Pressable } from "@/components/ui/pressable"

type Filter = "all" | "active" | "changed" | "merged"

const FILTER_TEST: Record<Filter, (w: Worktree) => boolean> = {
  all: () => true,
  active: (w) => w.active,
  changed: (w) => w.changed > 0,
  merged: (w) => !w.main && w.pr?.state === "merged",
}

const FILTERS: { id: Filter; label: string }[] = [
  { id: "all", label: "All" },
  { id: "active", label: "Active now" },
  { id: "changed", label: "Uncommitted changes" },
  { id: "merged", label: "PR merged" },
]

/** Credentials that were pushed: deleting the line doesn't take them back. */
function Leaked({ all }: { all: NonNullable<Worktree["leaked"]> }) {
  return (
    <div className="flex flex-col gap-1">
      <p className="font-medium">
        These credentials were pushed. Revoke them where they were made: taking
        them out of the code isn&apos;t enough.
      </p>
      <ul className="flex flex-col gap-1">
        {all.map((l) => (
          <li
            key={`${l.commit}:${l.path}:${l.what}:${l.starts}`}
            className="flex flex-wrap gap-x-3"
          >
            <Mono>{l.path}</Mono>
            <span className="text-muted-foreground">
              {l.what}
              {l.starts ? `, starting ${l.starts}` : ""}
            </span>
            <span className="text-muted-foreground">
              commit <Mono>{l.commit?.slice(0, 10)}</Mono> on {l.pushed}
            </span>
          </li>
        ))}
      </ul>
    </div>
  )
}

/** What the base changed in files this branch takes out: git asks once, at the merge. */
function DroppedChanges({ d }: { d: NonNullable<Worktree["dropped"]> }) {
  if (d.not_checked)
    return (
      <p className="text-muted-foreground">
        Not checked whether it drops changes of {d.base}: {d.not_checked}.
      </p>
    )
  return (
    <div className="flex flex-col gap-1">
      <p className="font-medium">
        {d.base} changed these files after the branch started, and the branch
        takes them out. Are those changes still needed somewhere?
      </p>
      <ul className="flex flex-col gap-1">
        {d.files.map((f) => (
          <li key={f.path} className="flex flex-wrap gap-x-3">
            <Mono>{f.path}</Mono>
            <span className="text-muted-foreground">
              {f.how === "deleted"
                ? "deleted here"
                : `${num(f.lines_gone)} of ${num(f.lines)} lines rewritten here`}
            </span>
            {f.commits.map((c) => (
              <span key={c.commit} className="text-muted-foreground">
                <Mono>{c.commit}</Mono> {c.subject}
                {c.merged ? " (merged here)" : ""}
              </span>
            ))}
          </li>
        ))}
      </ul>
    </div>
  )
}

function home(path: string) {
  return path.replace(/^\/Users\/[^/]+/, "~").replace(/^\/home\/[^/]+/, "~")
}

export function WorktreesPage() {
  const all = useHub((s) => s.worktrees)
  const read = useHub((s) => s.worktreesRead)
  const error = useHub((s) => s.worktreesError)
  const reload = useHub((s) => s.loadWorktrees)
  const now = useNow(5000)
  const [params, setParams] = useSearchParams()
  const filter = oneOf(
    params.get("filter"),
    FILTERS.map((f) => f.id),
    "all"
  )
  const [query, setQuery] = useState(params.get("q") ?? "")
  const risk = useConflictRisk()
  const [open, setOpen] = useState<string | null>(null)
  const life = useLifecycle()
  const agents = useWorktreeAgents()
  const made = useMemo(
    () => new Map(life?.worktrees.map((m) => [m.path, m]) ?? []),
    [life]
  )
  // Who made it: the agent its location tells, else the one gittem made it for.
  const list = useMemo(() => {
    const seen = (w: Worktree) =>
      Math.max(w.last_activity ?? w.head_time, made.get(w.path)?.created ?? 0)
    return Object.values(all)
      .map((w) => {
        const by = made.get(w.path)?.by
        return w.agent || !by ? w : { ...w, agent: by }
      })
      .sort(
        (a, b) =>
          Number(b.main) - Number(a.main) ||
          Number(b.active) - Number(a.active) ||
          seen(b) - seen(a)
      )
  }, [all, made])

  const ql = query.trim().toLowerCase()
  const shown = list.filter(
    (w) =>
      FILTER_TEST[filter](w) &&
      (!ql ||
        [w.branch, w.path, w.agent, w.head_subject, w.pr?.title].some((x) =>
          x?.toLowerCase().includes(ql)
        ))
  )
  const count = (f: Filter) => list.filter(FILTER_TEST[f]).length

  return (
    <Page>
      <PageHeader
        title="Worktrees"
        actions={
          life && (
            <NewWorktreeButton
              base={life?.template?.base}
              onCreated={(path) => setOpen(path)}
            />
          )
        }
      />
      {list.length === 0 ? (
        error ? (
          <LoadError what="the worktrees" error={error} onRetry={reload} />
        ) : (
          <EmptyState
            icon={GitBranchIcon}
            title={read ? "No worktrees" : "Reading worktrees…"}
          >
            The hub lists the project's git worktrees and watches them for
            changes.
          </EmptyState>
        )
      ) : (
        <>
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
            <Stat
              label="Worktrees"
              value={num(list.length)}
              hint={`${num(list.filter((w) => w.agent).length)} made by agents`}
            />
            <Stat
              label="Active now"
              value={num(count("active"))}
              hint="written to in the last 2 min"
              tone={count("active") ? "success" : "default"}
            />
            <Stat
              label="Uncommitted changes"
              value={num(count("changed"))}
              hint={`${num(list.reduce((n, w) => n + w.changed, 0))} files in all`}
            />
            <Stat
              label="PR merged"
              value={num(count("merged"))}
              hint="done: safe to remove once you've checked them"
            />
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {FILTERS.map((f) => (
              <Pressable
                key={f.id}
                aria-pressed={filter === f.id}
                onClick={() =>
                  setParams(
                    (p) => {
                      if (f.id === "all") p.delete("filter")
                      else p.set("filter", f.id)
                      return p
                    },
                    { replace: true }
                  )
                }
                className={cn(
                  "flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs transition-colors",
                  filter === f.id
                    ? "border-foreground bg-foreground text-background"
                    : "text-muted-foreground hover:bg-muted hover:text-foreground"
                )}
              >
                {f.label}{" "}
                <span className="tabular-nums opacity-70">{count(f.id)}</span>
              </Pressable>
            ))}
            <Input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Filter by branch, path, agent, PR"
              className="ml-auto h-8 w-64"
            />
          </div>
          {life && <TemplateLine life={life} now={now} />}
          <div className="overflow-hidden rounded-xl border">
            {shown.map((w) => (
              <WorktreeRow
                key={w.path}
                w={w}
                made={made.get(w.path)}
                agents={agents.data}
                reloadAgents={agents.reload}
                risk={risk.byWorktree.get(w.path)}
                now={now}
                open={open === w.path}
                onToggle={() => setOpen(open === w.path ? null : w.path)}
              />
            ))}
            {shown.length === 0 && (
              <div className="px-4 py-8 text-center text-sm text-muted-foreground">
                No worktrees match.
              </div>
            )}
          </div>
          {life && <Trash life={life} now={now} />}
        </>
      )}
    </Page>
  )
}

function PrBadge({ pr }: { pr: NonNullable<Worktree["pr"]> }) {
  const Icon = pr.state === "merged" ? GitMergeIcon : GitPullRequestIcon
  return (
    <Link
      to={`/pulls?q=${pr.number}${pr.state === "open" || pr.state === "draft" ? "" : "&state=recent"}`}
      onClick={(e) => e.stopPropagation()}
      title={pr.title}
      className={cn(
        "inline-flex shrink-0 items-center gap-1 rounded-md border px-1.5 py-0.5 text-[11px] tabular-nums hover:bg-muted",
        pr.state === "merged" && "text-merged",
        pr.state === "open" && "text-success",
        (pr.state === "closed" || pr.state === "draft") &&
          "text-muted-foreground"
      )}
    >
      <Icon className="size-3" />#{pr.number} {pr.state}
    </Link>
  )
}

function WorktreeRow({
  w,
  made,
  agents,
  reloadAgents,
  risk,
  now,
  open,
  onToggle,
}: {
  w: Worktree
  made?: WorktreeLifecycle["worktrees"][number]
  agents: WorktreeAgents | null
  reloadAgents: () => void
  risk: Parameters<typeof ConflictBadge>[0]["risk"]
  now: number
  open: boolean
  onToggle: () => void
}) {
  const working = agentWorking(agents?.runs.find((r) => r.path === w.path))
  const activity = Math.max(w.last_activity ?? w.head_time, made?.created ?? 0)
  return (
    <div className="border-b last:border-b-0">
      {/* A div, not a button: the row holds links and the watch button. */}
      <div
        role="button"
        tabIndex={0}
        aria-expanded={open}
        onClick={onToggle}
        onKeyDown={(e) => {
          if (e.target !== e.currentTarget) return
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault()
            onToggle()
          }
        }}
        className="flex w-full min-w-0 cursor-pointer items-center gap-3 px-4 py-2.5 text-left outline-hidden hover:bg-muted/50 focus-visible:bg-muted/50"
      >
        <ChevronRightIcon
          className={cn(
            "size-3.5 shrink-0 text-muted-foreground transition-transform",
            open && "rotate-90"
          )}
        />
        <span className="w-2 shrink-0">
          {w.active ? (
            <StatusDot label={"Being edited now"} tone="success" pulse />
          ) : w.error ? (
            <StatusDot label={w.error ?? "Error"} tone="destructive" />
          ) : null}
        </span>
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <div className="flex min-w-0 items-center gap-2 max-md:flex-wrap">
            <Mono className="truncate text-[13px] font-medium">
              {w.branch ?? `detached at ${w.head.slice(0, 8)}`}
            </Mono>
            {w.main && <Badge variant="outline">main checkout</Badge>}
            {w.agent && <Badge variant="secondary">{w.agent}</Badge>}
            {working && <Badge variant="outline">agent working</Badge>}
            {w.pr && <PrBadge pr={w.pr} />}
            <ConflictBadge risk={risk} />
            {!!w.leaked?.length && (
              <Badge
                variant="outline"
                className="text-destructive"
                title="A remote has them: they need revoking"
              >
                {num(w.leaked.length)} credential
                {w.leaked.length === 1 ? "" : "s"} pushed
              </Badge>
            )}
            {!!w.dropped?.files.length && (
              <Badge
                variant="outline"
                className="text-warning"
                title={`${w.dropped.base} changed files this branch deletes or rewrites`}
              >
                drops {num(w.dropped.files.length)} change
                {w.dropped.files.length === 1 ? "" : "s"}
              </Badge>
            )}
          </div>
          <div className="flex min-w-0 items-center gap-x-2 text-xs text-muted-foreground max-md:flex-wrap">
            <span className="truncate">{w.head_subject || "—"}</span>
            <span className="break-all md:shrink-0">· {home(w.path)}</span>
          </div>
        </div>
        <div className="hidden shrink-0 items-center gap-3 text-xs text-muted-foreground tabular-nums md:flex">
          {w.base && (w.ahead > 0 || w.behind > 0) && (
            <span title={`vs ${w.base}`} className="flex items-center gap-1.5">
              <span className="flex items-center">
                <ArrowUpIcon className="size-3" />
                {num(w.ahead)}
              </span>
              <span className="flex items-center">
                <ArrowDownIcon className="size-3" />
                {num(w.behind)}
              </span>
            </span>
          )}
          <span
            className={cn(
              "w-24 text-right",
              w.changed > 0 && "text-foreground"
            )}
          >
            {w.changed > 0 ? `${num(w.changed)} changed` : "clean"}
          </span>
          <span
            className="w-20 text-right"
            title={w.last_activity ? "last write" : "last commit"}
          >
            {timeAgo(activity, now)}
          </span>
        </div>
        {!w.main && (
          <WatchButton
            worktree={w.path}
            branch={w.branch}
            label={w.branch ?? home(w.path)}
          />
        )}
      </div>
      {open && (
        <div className="flex flex-col gap-2 border-t bg-muted/20 px-4 py-3 pl-14 text-xs">
          {!!w.leaked?.length && <Leaked all={w.leaked} />}
          {w.dropped && <DroppedChanges d={w.dropped} />}
          <div className="flex flex-wrap gap-x-4 gap-y-1 text-muted-foreground">
            <span>
              <Mono>{w.path}</Mono>
            </span>
            <span>HEAD {w.head.slice(0, 10)}</span>
            {w.base && (
              <span>
                {num(w.ahead)} ahead, {num(w.behind)} behind {w.base}
              </span>
            )}
            {w.staged > 0 && <span>{num(w.staged)} staged</span>}
            {w.untracked > 0 && <span>{num(w.untracked)} untracked</span>}
            {w.conflicted > 0 && (
              <span className="text-destructive">
                {num(w.conflicted)} conflicted
              </span>
            )}
            {w.locked && <span>locked</span>}
            {w.error && <span className="text-destructive">{w.error}</span>}
            <span>checked {timeAgo(w.checked_at, now)}</span>
            {made?.how && (
              <span>
                {made.how === "adopted" ? "set up" : "made"} by gittem
                {made.by ? ` for ${made.by}` : ""}
                {made.ms != null ? ` in ${(made.ms / 1000).toFixed(1)}s` : ""}
              </span>
            )}
            {made && made.port_offset > 0 && (
              <span>services on their port + {made.port_offset}</span>
            )}
            {w.pr && (
              <a
                href={w.pr.url}
                target="_blank"
                rel="noreferrer"
                className="flex items-center gap-1 text-foreground hover:underline"
              >
                {w.pr.title} <ExternalLinkIcon className="size-3" />
              </a>
            )}
          </div>
          {!w.main && (
            <div className="flex flex-wrap gap-2">
              <WorktreeActions path={w.path} />
              <RemoveWorktreeButton w={w} />
            </div>
          )}
          {!w.main && agents && (
            <WorktreeAgent
              path={w.path}
              data={agents}
              reload={reloadAgents}
              now={now}
            />
          )}
          <WorktreeHealth path={w.path} main={w.main} />
          <WorktreeSnapshots
            path={w.path}
            state={`${w.head}:${w.changed}`}
            now={now}
          />
          {w.files.length > 0 ? (
            <div className="flex flex-col">
              {w.files.map((f) => (
                <div
                  key={f.path}
                  className="flex min-w-0 items-center gap-2 py-0.5"
                >
                  <span
                    className={cn(
                      "w-20 shrink-0",
                      f.status === "conflicted"
                        ? "text-destructive"
                        : "text-muted-foreground"
                    )}
                  >
                    {f.status}
                    {f.staged ? " ·s" : ""}
                  </span>
                  <Mono className="truncate">{f.path}</Mono>
                </div>
              ))}
              {w.changed > w.files.length && (
                <div className="pt-1 text-muted-foreground">
                  and {num(w.changed - w.files.length)} more
                </div>
              )}
            </div>
          ) : (
            <div className="text-muted-foreground">No uncommitted changes.</div>
          )}
        </div>
      )}
    </div>
  )
}
