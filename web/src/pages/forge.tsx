import { useMemo, useState } from "react"
import { Link, Navigate, useSearchParams } from "react-router"
import {
  ConflictBadge,
  useConflictRisk,
  WatchButton,
} from "@/components/app/work"
import {
  CircleCheckIcon,
  CircleDashedIcon,
  CircleDotIcon,
  CircleXIcon,
  ExternalLinkIcon,
  GitMergeIcon,
  GitPullRequestDraftIcon,
  GitPullRequestIcon,
  KanbanIcon,
  MessageSquareIcon,
  EyeIcon,
  RefreshCwIcon,
  SearchIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type { ChangeRequest, ForgeView } from "@/api/types"
import { useApi } from "@/api/use-api"
import { GithubIcon } from "@/components/app/brand-icons"
import { EmptyState, Mono, Page, PageHeader, Stat } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Skeleton } from "@/components/ui/skeleton"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { num, timeAgo } from "@/lib/format"
import { cn } from "@/lib/utils"
import { useNow } from "@/lib/use-now"

const TABS = ["pulls", "issues", "boards"] as const
type Tab = (typeof TABS)[number]

const ago = (iso: string, now: number) => timeAgo(Date.parse(iso), now)

export function ForgePage() {
  const projectId = useHub(currentProjectId)
  const [params, setParams] = useSearchParams()
  const tab = (TABS as readonly string[]).includes(params.get("tab") ?? "")
    ? (params.get("tab") as Tab)
    : "pulls"
  const [nonce, setNonce] = useState(0)
  const { data, error, loading } = useApi(
    () => api.forge(nonce > 0),
    [projectId, nonce]
  )
  const now = useNow(30000)

  const repo = data?.repo
  // CI/CD runs moved to Jobs, next to the jobs run on your own machines.
  if (params.get("tab") === "runs") {
    const q = params.get("q")
    return (
      <Navigate
        to={`/jobs?source=ci${q ? `&q=${encodeURIComponent(q)}` : ""}`}
        replace
      />
    )
  }
  return (
    <Page>
      <PageHeader
        icon={GitPullRequestIcon}
        title="Pull requests"
        description={
          repo ? (
            <>
              <a
                href={repo.web_url}
                target="_blank"
                rel="noreferrer"
                className="hover:underline"
              >
                <Mono>
                  {repo.owner}/{repo.name}
                </Mono>
              </a>{" "}
              stays the origin: its pull requests, CI/CD runs, issues and
              project boards, read live and shown next to the code. Updated{" "}
              {data && timeAgo(data.fetched_at, now)}.
            </>
          ) : (
            "Keep GitHub as the origin: gittem reads its pull requests, CI/CD runs, issues and boards and shows them next to the code."
          )
        }
        actions={
          <>
            {repo && (
              <Button
                variant="outline"
                render={
                  <a href={repo.web_url} target="_blank" rel="noreferrer" />
                }
              >
                <GithubIcon /> Open on GitHub
              </Button>
            )}
            <Button
              variant="outline"
              disabled={loading}
              onClick={() => setNonce((n) => n + 1)}
            >
              <RefreshCwIcon className={cn(loading && "animate-spin")} />{" "}
              Refresh
            </Button>
          </>
        }
      />
      {error && !data && (
        <EmptyState icon={GitPullRequestIcon} title="Couldn't read GitHub">
          {error}
        </EmptyState>
      )}
      {loading && !data && <Skeleton className="h-96 rounded-xl" />}
      {data && !repo && (
        <EmptyState
          icon={GitPullRequestIcon}
          title="This project isn't on GitHub"
        >
          {data.error ?? "Its `origin` remote doesn't point at GitHub."} GitLab,
          Bitbucket and others are next.
        </EmptyState>
      )}
      {data &&
        repo &&
        data.error &&
        data.open_pulls.length === 0 &&
        data.runs.length === 0 && (
          <EmptyState icon={GitPullRequestIcon} title="Couldn't read GitHub">
            {data.error}
          </EmptyState>
        )}
      {data &&
        repo &&
        (data.open_pulls.length > 0 ||
          data.runs.length > 0 ||
          data.issues.length > 0) && (
          <>
            {data.error && (
              <div className="rounded-lg border border-warning/40 px-3 py-2 text-sm text-warning">
                {data.error} Showing the last good data.
              </div>
            )}
            <Summary data={data} />
            <Tabs
              value={tab}
              onValueChange={(v) => {
                const next = new URLSearchParams(params)
                next.set("tab", String(v))
                setParams(next, { replace: true })
              }}
            >
              <TabsList>
                <TabsTrigger value="pulls">
                  <GitPullRequestIcon /> Pull requests{" "}
                  <span className="font-mono text-muted-foreground">
                    {num(data.open_pulls_total)}
                  </span>
                </TabsTrigger>
                <TabsTrigger value="issues">
                  <CircleDotIcon /> Issues{" "}
                  <span className="font-mono text-muted-foreground">
                    {num(data.issues_total)}
                  </span>
                </TabsTrigger>
                <TabsTrigger value="boards">
                  <KanbanIcon /> Projects{" "}
                  <span className="font-mono text-muted-foreground">
                    {data.boards.length}
                  </span>
                </TabsTrigger>
              </TabsList>
            </Tabs>
            {tab === "pulls" && <Pulls data={data} now={now} />}
            {tab === "issues" && <Issues data={data} now={now} />}
            {tab === "boards" && <Boards data={data} />}
          </>
        )}
    </Page>
  )
}

function Summary({ data }: { data: ForgeView }) {
  const failing = data.open_pulls.filter((p) => p.checks === "failure").length
  const approved = data.open_pulls.filter((p) => p.review === "approved").length
  const waiting = data.open_pulls.filter(
    (p) => p.review === "review_required"
  ).length
  const changes = data.open_pulls.filter(
    (p) => p.review === "changes_requested"
  ).length
  return (
    <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
      <Stat
        label="Open pull requests"
        value={num(data.open_pulls_total)}
        icon={GitPullRequestIcon}
        hint={`${approved} approved of the latest ${data.open_pulls.length}`}
      />
      <Stat
        label="Failing checks"
        value={failing}
        icon={CircleXIcon}
        tone={failing > 0 ? "destructive" : "default"}
        hint={`on the latest ${data.open_pulls.length} open PRs`}
      />
      <Stat
        label="Awaiting review"
        value={num(waiting)}
        icon={EyeIcon}
        hint={`${changes} with changes requested`}
      />
      <Stat
        label="Open issues"
        value={num(data.issues_total)}
        icon={CircleDotIcon}
      />
    </div>
  )
}

/** `?q=` prefills the filter, so other pages can link to one PR or branch. */
function useFilter<T>(items: T[], text: (t: T) => string) {
  const [params] = useSearchParams()
  const [q, setQ] = useState(params.get("q") ?? "")
  const rows = useMemo(() => {
    const s = q.trim().toLowerCase()
    return s ? items.filter((i) => text(i).toLowerCase().includes(s)) : items
  }, [items, q, text])
  const box = (
    <div className="relative max-w-sm">
      <SearchIcon className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
      <Input
        value={q}
        onChange={(e) => setQ(e.target.value)}
        placeholder="Filter…"
        className="pl-9"
      />
    </div>
  )
  return { rows, box }
}

const pullText = (p: ChangeRequest) =>
  `${p.number} ${p.title} ${p.author} ${p.branch} ${p.labels.join(" ")}`

function Pulls({ data, now }: { data: ForgeView; now: number }) {
  const [params] = useSearchParams()
  const [which, setWhich] = useState<"open" | "recent">(
    params.get("state") === "recent" ? "recent" : "open"
  )
  const risk = useConflictRisk()
  const { rows, box } = useFilter(
    which === "open" ? data.open_pulls : data.recent_pulls,
    pullText
  )
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-3">
        <Tabs
          value={which}
          onValueChange={(v) => setWhich(v as "open" | "recent")}
        >
          <TabsList>
            <TabsTrigger value="open">Open</TabsTrigger>
            <TabsTrigger value="recent">Recently merged or closed</TabsTrigger>
          </TabsList>
        </Tabs>
        {box}
        {which === "open" && data.open_pulls_total > data.open_pulls.length && (
          <span className="text-xs text-muted-foreground">
            latest {data.open_pulls.length} of {num(data.open_pulls_total)}, by
            last update
          </span>
        )}
      </div>
      <Card className="divide-y py-0">
        {rows.length === 0 && (
          <div className="p-6 text-center text-sm text-muted-foreground">
            None.
          </div>
        )}
        {rows.map((p) => (
          <div
            key={p.number}
            className="group/pr relative flex items-start gap-3 px-4 py-3 hover:bg-muted/40"
          >
            <PullIcon state={p.state} />
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                <a
                  href={p.url}
                  target="_blank"
                  rel="noreferrer"
                  className="font-medium hover:underline"
                >
                  {p.title}
                </a>
                {p.state !== "merged" && p.state !== "closed" && (
                  <ConflictBadge risk={risk.byPr.get(p.number)} />
                )}
                {p.labels.map((l) => (
                  <Badge
                    key={l}
                    variant="outline"
                    className="h-5 text-[10.5px]"
                  >
                    {l}
                  </Badge>
                ))}
              </div>
              <div className="mt-0.5 flex flex-wrap gap-x-3 text-xs text-muted-foreground">
                <span className="font-mono">#{p.number}</span>
                <span>{p.author}</span>
                <span className="font-mono">
                  {p.branch} → {p.base}
                </span>
                <span>updated {ago(p.updated_at, now)}</span>
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-3 text-xs">
              <span className="font-mono">
                <span className="text-success">+{num(p.additions)}</span>{" "}
                <span className="text-destructive">−{num(p.deletions)}</span>
              </span>
              <Review review={p.review} />
              {p.checks === "failure" ? (
                <Link
                  to={`/jobs?source=ci&q=${encodeURIComponent(p.branch)}`}
                  title="See this branch's CI runs on Jobs"
                  className="hover:underline"
                >
                  <Checks checks={p.checks} />
                </Link>
              ) : (
                <Checks checks={p.checks} />
              )}
              {(p.state === "open" || p.state === "draft") && (
                <WatchButton pr={p.number} label={`#${p.number}`} />
              )}
            </div>
          </div>
        ))}
      </Card>
    </div>
  )
}

function PullIcon({ state }: { state: ChangeRequest["state"] }) {
  if (state === "merged")
    return <GitMergeIcon className="mt-0.5 size-4 shrink-0 text-primary" />
  if (state === "draft")
    return (
      <GitPullRequestDraftIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
    )
  if (state === "closed")
    return (
      <GitPullRequestIcon className="mt-0.5 size-4 shrink-0 text-destructive" />
    )
  return <GitPullRequestIcon className="mt-0.5 size-4 shrink-0 text-success" />
}

function Review({ review }: { review: ChangeRequest["review"] }) {
  const map = {
    approved: ["Approved", "text-success"],
    changes_requested: ["Changes requested", "text-destructive"],
    review_required: ["Review required", "text-muted-foreground"],
    none: ["", ""],
  } as const
  const [label, cls] = map[review]
  return label ? (
    <span className={cn("hidden md:inline", cls)}>{label}</span>
  ) : null
}

function Checks({ checks }: { checks: ChangeRequest["checks"] }) {
  if (checks === "success")
    return (
      <CircleCheckIcon
        className="size-4 text-success"
        aria-label="checks passed"
      />
    )
  if (checks === "failure")
    return (
      <CircleXIcon
        className="size-4 text-destructive"
        aria-label="checks failed"
      />
    )
  if (checks === "pending")
    return (
      <CircleDashedIcon
        className="size-4 text-warning"
        aria-label="checks running"
      />
    )
  return <span className="size-4" />
}

function Issues({ data, now }: { data: ForgeView; now: number }) {
  const { rows, box } = useFilter(
    data.issues,
    (i) =>
      `${i.number} ${i.title} ${i.author} ${i.labels.join(" ")} ${i.assignees.join(" ")}`
  )
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-3">
        {box}
        {data.issues_total > data.issues.length && (
          <span className="text-xs text-muted-foreground">
            latest {data.issues.length} of {num(data.issues_total)}, by last
            update
          </span>
        )}
      </div>
      <Card className="divide-y py-0">
        {rows.map((i) => (
          <a
            key={i.number}
            href={i.url}
            target="_blank"
            rel="noreferrer"
            className="flex items-start gap-3 px-4 py-3 hover:bg-muted/40"
          >
            <CircleDotIcon className="mt-0.5 size-4 shrink-0 text-success" />
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                <span className="font-medium">{i.title}</span>
                {i.labels.map((l) => (
                  <Badge
                    key={l}
                    variant="outline"
                    className="h-5 text-[10.5px]"
                  >
                    {l}
                  </Badge>
                ))}
              </div>
              <div className="mt-0.5 flex flex-wrap gap-x-3 text-xs text-muted-foreground">
                <span className="font-mono">#{i.number}</span>
                <span>opened by {i.author}</span>
                <span>updated {ago(i.updated_at, now)}</span>
                {i.assignees.length > 0 && (
                  <span>→ {i.assignees.join(", ")}</span>
                )}
              </div>
            </div>
            {i.comments > 0 && (
              <span className="flex shrink-0 items-center gap-1 text-xs text-muted-foreground">
                <MessageSquareIcon className="size-3.5" /> {i.comments}
              </span>
            )}
          </a>
        ))}
      </Card>
    </div>
  )
}

function Boards({ data }: { data: ForgeView }) {
  const [pick, setPick] = useState(0)
  if (data.boards.length === 0)
    return (
      <EmptyState icon={KanbanIcon} title="No project boards">
        None are linked to this repository, or the GitHub token lacks the{" "}
        <Mono>read:project</Mono> scope (
        <Mono>gh auth refresh -s read:project</Mono>).
      </EmptyState>
    )
  const b = data.boards[Math.min(pick, data.boards.length - 1)]
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        {data.boards.map((x, i) => (
          <Button
            key={x.number}
            size="sm"
            variant={x === b ? "secondary" : "ghost"}
            onClick={() => setPick(i)}
          >
            {x.title}
          </Button>
        ))}
        <a
          href={b.url}
          target="_blank"
          rel="noreferrer"
          className="ml-auto flex items-center gap-1 text-xs text-muted-foreground hover:underline"
        >
          Open board <ExternalLinkIcon className="size-3" />
        </a>
      </div>
      <p className="text-xs text-muted-foreground">
        Open items only (
        {num(b.columns.reduce((a, c) => a + c.items.length, 0))} shown,{" "}
        {num(b.items)} open).
      </p>
      <div className="gm-scroll flex gap-3 overflow-x-auto pb-2">
        {b.columns.map((c) => (
          <div
            key={c.name}
            className="flex w-72 shrink-0 flex-col gap-2 rounded-xl border bg-muted/20 p-2"
          >
            <div className="flex items-center justify-between px-1 text-xs font-semibold">
              {c.name}{" "}
              <span className="font-mono font-normal text-muted-foreground">
                {c.items.length}
              </span>
            </div>
            {c.items.map((it, k) => (
              <a
                key={k}
                href={it.url ?? b.url}
                target="_blank"
                rel="noreferrer"
                className="flex shrink-0 flex-col gap-1 rounded-lg border bg-card px-2.5 py-2 text-[13px] hover:border-foreground/30"
              >
                <span className="line-clamp-2">{it.title}</span>
                <span className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
                  {it.kind === "pull_request" ? (
                    <GitPullRequestIcon className="size-3" />
                  ) : it.kind === "issue" ? (
                    <CircleDotIcon className="size-3" />
                  ) : null}
                  {it.number ? `#${it.number}` : "draft"}
                </span>
              </a>
            ))}
          </div>
        ))}
      </div>
    </div>
  )
}
