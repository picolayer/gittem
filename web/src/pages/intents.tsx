import { Link, useParams } from "react-router"
import {
  ArrowLeftIcon,
  BotIcon,
  FileCheck2Icon,
  GitBranchIcon,
  GitPullRequestIcon,
  LayersIcon,
  MessageSquareIcon,
  PlusIcon,
  RocketIcon,
  ShieldCheckIcon,
  TargetIcon,
  UserIcon,
} from "lucide-react"

import { Avatar, CheckIcon, Pill, RiskBadge } from "@/components/app/mock-ui"
import { EmptyState, Mono, Page, PageHeader } from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  soon,
  SoonButton,
} from "@/components/app/preview"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card"
import { cn } from "@/lib/utils"
import {
  INTENTS,
  LIFECYCLE,
  type Intent,
  type IntentState,
} from "@/mock/intents"
import { SemanticDiff, VisualChanges } from "./intent-review"
import { VisualChoice } from "./visual-choice"

const STATE_CLS: Partial<Record<IntentState, string>> = {
  proposed: "text-muted-foreground",
  specced: "text-chart-5",
  building: "text-info",
  "in review": "text-warning",
  approved: "text-chart-2",
  shipping: "text-primary",
  shipped: "text-success",
  verified: "text-success",
  "rolled back": "text-destructive",
}

export function StateBadge({ state }: { state: IntentState }) {
  return (
    <span
      className={cn(
        "inline-flex h-5 items-center gap-1.5 rounded-full border px-2 text-[11px] font-medium",
        STATE_CLS[state]
      )}
    >
      <span className="size-1.5 rounded-full bg-current" />
      {state}
    </span>
  )
}

function Lifecycle({ state }: { state: IntentState }) {
  const idx = LIFECYCLE.indexOf(state)
  return (
    <div className="flex items-center gap-1 overflow-x-auto">
      {LIFECYCLE.map((s, i) => (
        <div key={s} className="flex items-center gap-1">
          <div
            className={cn(
              "rounded-md px-2.5 py-1 text-xs font-medium whitespace-nowrap",
              i < idx && "bg-primary/10 text-primary",
              i === idx && "bg-primary text-primary-foreground",
              (i > idx || idx === -1) && "bg-muted/50 text-muted-foreground"
            )}
          >
            {s}
          </div>
          {i < LIFECYCLE.length - 1 && (
            <div
              className={cn(
                "h-px w-3",
                i < idx ? "bg-primary/50" : "bg-border"
              )}
            />
          )}
        </div>
      ))}
      {state === "rolled back" && (
        <Badge variant="destructive">rolled back</Badge>
      )}
    </div>
  )
}

function IntentDetail({ intent: it }: { intent: Intent }) {
  return (
    <Page>
      <div>
        <Button variant="ghost" size="sm" render={<Link to="/intents" />}>
          <ArrowLeftIcon /> Intents
        </Button>
      </div>
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <Mono className="text-muted-foreground">{it.id}</Mono>
            <StateBadge state={it.state} />
            <RiskBadge risk={it.risk} zone={it.zone} />
            <Pill>
              from {it.source.kind} · {it.source.ref}
            </Pill>
            <PreviewBadge />
          </div>
          <h1 className="mt-2 text-2xl font-semibold tracking-tight">
            {it.title}
          </h1>
          <p className="mt-1 max-w-3xl text-sm text-muted-foreground">
            {it.goal}
          </p>
        </div>
        <div className="flex gap-2">
          <SoonButton feature="Guided review">
            <BotIcon /> Guided review
          </SoonButton>
          <Button onClick={() => soon("Approving intents")}>
            <ShieldCheckIcon /> Approve
          </Button>
        </div>
      </div>
      <Lifecycle state={it.state} />

      <div className="grid gap-6 xl:grid-cols-[1fr_420px]">
        <div className="flex min-w-0 flex-col gap-6">
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <FileCheck2Icon className="size-4 text-primary" /> Spec{" "}
                <Pill>{it.spec.system}</Pill>
              </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-1.5">
              {it.spec.items.length === 0 && (
                <div className="text-sm text-muted-foreground">
                  No spec items linked.
                </div>
              )}
              {it.spec.items.map((s) => (
                <div
                  key={s.id}
                  className="flex items-center gap-3 rounded-lg border bg-muted/20 px-3 py-2 text-sm"
                >
                  <CheckIcon
                    status={
                      s.met === null ? "pending" : s.met ? "pass" : "fail"
                    }
                  />
                  <Mono className="text-xs text-muted-foreground">{s.id}</Mono>
                  <span>{s.text}</span>
                </div>
              ))}
            </CardContent>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <LayersIcon className="size-4 text-primary" /> Stacked changes
                <span className="text-xs font-normal text-muted-foreground">
                  mirrored as GitHub PRs
                </span>
              </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col">
              {it.stacks.map((s, i) => (
                <div
                  key={s.branch}
                  className="relative flex gap-3 pb-3 last:pb-0"
                >
                  {i < it.stacks.length - 1 && (
                    <div className="absolute top-6 left-[11px] h-full w-px bg-border" />
                  )}
                  <div className="z-10 flex size-6 shrink-0 items-center justify-center rounded-full border bg-card font-mono text-[11px]">
                    {i + 1}
                  </div>
                  <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1 rounded-lg border px-3 py-2">
                    <span className="text-sm font-medium">{s.title}</span>
                    <span className="flex items-center gap-1 font-mono text-xs text-muted-foreground">
                      <GitBranchIcon className="size-3" />
                      {s.branch}
                    </span>
                    <span className="ml-auto flex items-center gap-2 font-mono text-xs">
                      <span className="text-success">+{s.add}</span>
                      <span className="text-destructive">−{s.del}</span>
                      {s.pr && (
                        <span className="flex items-center gap-1 text-muted-foreground">
                          <GitPullRequestIcon className="size-3" />
                          {s.pr}
                        </span>
                      )}
                      <Pill>{s.status}</Pill>
                    </span>
                  </div>
                </div>
              ))}
              {it.stacks.length === 0 && (
                <div className="text-sm text-muted-foreground">
                  No changes yet. Waiting for an agent to claim it.
                </div>
              )}
            </CardContent>
          </Card>

          {it.id === "INT-142" && <SemanticDiff />}

          {it.variants.length > 0 && <VisualChoice />}

          {it.id === "INT-142" && <VisualChanges />}

          <Card>
            <CardHeader>
              <CardTitle>Evidence</CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col divide-y">
              {it.evidence.length === 0 && (
                <div className="text-sm text-muted-foreground">
                  No evidence yet.
                </div>
              )}
              {it.evidence.map((e) => (
                <div
                  key={e.name}
                  className="flex items-center gap-3 py-2 text-sm"
                >
                  <CheckIcon status={e.status} />
                  <span className="font-medium">{e.name}</span>
                  <span className="ml-auto text-right text-xs text-muted-foreground">
                    {e.detail}
                  </span>
                </div>
              ))}
              {it.id === "INT-142" && (
                <Link
                  to="/ui-tests"
                  className="flex items-center gap-3 py-2 text-sm hover:bg-muted/40"
                >
                  <CheckIcon status="pass" />
                  <span className="font-medium">Behaviour verified</span>
                  <span className="ml-auto text-right text-xs text-muted-foreground">
                    6/6 generated tests pass · 1 flaky · no perf regressions →
                  </span>
                </Link>
              )}
            </CardContent>
          </Card>
        </div>

        <div className="flex flex-col gap-6">
          <Card>
            <CardHeader>
              <CardTitle>Layered review</CardTitle>
              <p className="text-xs text-muted-foreground">
                Deterministic gates → intent conformance → specialized reviewers
                → human by exception
              </p>
            </CardHeader>
            <CardContent className="flex flex-col">
              {it.review.length === 0 && (
                <div className="text-sm text-muted-foreground">
                  Review starts when changes exist.
                </div>
              )}
              {it.review.map((r, i) => (
                <div
                  key={r.layer}
                  className="relative flex gap-3 pb-4 last:pb-0"
                >
                  {i < it.review.length - 1 && (
                    <div className="absolute top-5 left-[7.5px] h-full w-px bg-border" />
                  )}
                  <div className="z-10 bg-card">
                    <CheckIcon status={r.status} />
                  </div>
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-sm font-medium">{r.layer}</span>
                      <span className="font-mono text-[11px] text-muted-foreground">
                        {r.at}
                      </span>
                    </div>
                    <div className="text-xs text-muted-foreground">{r.who}</div>
                    <div
                      className={cn(
                        "mt-1 text-xs",
                        r.status === "fail"
                          ? "text-destructive"
                          : "text-foreground/80"
                      )}
                    >
                      {r.detail}
                    </div>
                  </div>
                </div>
              ))}
            </CardContent>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <RocketIcon className="size-4 text-primary" /> Delivery
              </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-2">
              {it.delivery.length === 0 && (
                <div className="text-sm text-muted-foreground">
                  Not deployed yet.
                </div>
              )}
              {it.delivery.map((d) => (
                <div
                  key={d.env}
                  className="flex items-center justify-between rounded-lg border px-3 py-2 text-sm"
                >
                  <span className="font-medium">{d.env}</span>
                  <span className="text-xs text-muted-foreground">
                    {d.status} {d.at !== "—" && `· ${d.at}`}
                  </span>
                </div>
              ))}
            </CardContent>
          </Card>

          <Card>
            <CardHeader>
              <CardTitle>People & agents</CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-2 text-sm">
              <div className="flex items-center gap-2">
                <UserIcon className="size-4 text-muted-foreground" /> Owner{" "}
                <span className="ml-auto font-medium">{it.owner}</span>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                {it.agents.map((a) => (
                  <span
                    key={a}
                    className="flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs"
                  >
                    <Avatar name={a} agent className="size-4 text-[8px]" /> {a}
                  </span>
                ))}
              </div>
              <div className="flex items-center gap-2 text-xs text-muted-foreground">
                <MessageSquareIcon className="size-3.5" /> repos:{" "}
                {it.repos.join(", ")}
              </div>
            </CardContent>
          </Card>
        </div>
      </div>
    </Page>
  )
}

export function IntentsPage() {
  const { id } = useParams()
  if (id) {
    const it = INTENTS.find((i) => i.id === id)
    return it ? (
      <IntentDetail intent={it} />
    ) : (
      <Page>
        <EmptyState icon={TargetIcon} title="Intent not found" />
      </Page>
    )
  }

  const counts = LIFECYCLE.map(
    (s) => [s, INTENTS.filter((i) => i.state === s).length] as const
  )

  return (
    <Page>
      <PageHeader
        icon={TargetIcon}
        title="Intents"
        badge={<PreviewBadge />}
        description="The unit of work that replaces the PR: goal, spec, stacked changes, variants, evidence and delivery in one object that agents and humans both work on."
        actions={
          <SoonButton feature="Creating intents" variant="default">
            <PlusIcon /> New intent
          </SoonButton>
        }
      />
      <PreviewBanner>
        Intents layer over your GitHub PRs in stages 1 and 2, so nothing has to
        migrate.
      </PreviewBanner>

      <div className="grid grid-cols-4 gap-2 lg:grid-cols-8">
        {counts.map(([s, c]) => (
          <div key={s} className="rounded-lg border bg-card px-3 py-2">
            <div className={cn("text-xs font-medium", STATE_CLS[s])}>{s}</div>
            <div className="text-xl font-semibold tabular-nums">{c}</div>
          </div>
        ))}
      </div>

      <Card className="gap-0 py-0">
        {INTENTS.map((it) => (
          <Link
            key={it.id}
            to={`/intents/${it.id}`}
            className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b px-4 py-3 transition-colors last:border-0 hover:bg-muted/40"
          >
            <Mono className="w-16 text-xs text-muted-foreground">{it.id}</Mono>
            <div className="min-w-0 flex-1">
              <div className="truncate font-medium">{it.title}</div>
              <div className="truncate text-xs text-muted-foreground">
                {it.source.kind} · {it.source.ref} · {it.stacks.length} changes
                {it.variants.length ? ` · ${it.variants.length} variants` : ""}
              </div>
            </div>
            <RiskBadge risk={it.risk} zone={it.zone} />
            <StateBadge state={it.state} />
            <div className="flex -space-x-1.5">
              {it.agents.slice(0, 3).map((a) => (
                <Avatar key={a} name={a} agent className="ring-2 ring-card" />
              ))}
            </div>
            <span className="w-20 text-right text-xs text-muted-foreground">
              {it.updated}
            </span>
          </Link>
        ))}
      </Card>
    </Page>
  )
}
