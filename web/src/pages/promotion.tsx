import { useState } from "react"
import { Link } from "react-router"
import {
  ArrowRightIcon,
  CalendarClockIcon,
  ChevronRightIcon,
  FlagIcon,
  GitBranchIcon,
  GitMergeIcon,
  SparklesIcon,
  Undo2Icon,
  WrenchIcon,
} from "lucide-react"

import { CheckIcon, Pill, RiskBadge } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader, SectionTitle } from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  soon,
  SoonButton,
} from "@/components/app/preview"
import { StatusDot } from "@/components/app/status"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { Checkbox } from "@/components/ui/checkbox"
import { cn } from "@/lib/utils"
import {
  ENV_CHAIN,
  FLAGS,
  GATES,
  HOTFIX,
  RESET,
  STALE_FLAGS,
  WAITING,
} from "@/mock/promotion"

function EnvChain() {
  return (
    <div className="grid gap-3 lg:grid-cols-[1fr_auto_1fr_auto_1fr] lg:items-stretch">
      {ENV_CHAIN.map((e, i) => (
        <div key={e.name} className="contents">
          <Card size="sm">
            <CardContent className="flex h-full flex-col gap-2.5">
              <div className="flex items-center gap-2">
                <StatusDot
                  tone={
                    e.health === "healthy"
                      ? "success"
                      : e.health === "soaking"
                        ? "warning"
                        : "destructive"
                  }
                />
                <span className="font-medium">{e.name}</span>
                <span className="flex items-center gap-1 font-mono text-xs text-muted-foreground">
                  <GitBranchIcon className="size-3" />
                  {e.branch}@{e.head}
                </span>
                <span className="ml-auto text-xs text-muted-foreground">
                  {e.health}
                </span>
              </div>
              <div className="text-[11px] text-muted-foreground">
                {e.target} · {e.data}
              </div>
              <div className="flex flex-1 flex-col gap-1 border-t pt-2">
                {e.intents.map((it) => (
                  <Link
                    key={it.id}
                    to={`/intents/${it.id}`}
                    className="flex items-center gap-2 rounded-md px-1 py-0.5 text-xs hover:bg-muted/60"
                  >
                    <Mono className="w-14 shrink-0 text-muted-foreground">
                      {it.id}
                    </Mono>
                    <span className="truncate">{it.title}</span>
                  </Link>
                ))}
              </div>
              <div className="text-[11px] text-muted-foreground">
                {i < ENV_CHAIN.length - 1
                  ? `${e.intents.length} ${e.intents.length === 1 ? "intent" : "intents"} not yet in ${ENV_CHAIN[i + 1].name}`
                  : "last promoted Mon 16:02 · verified"}
              </div>
            </CardContent>
          </Card>
          {i < ENV_CHAIN.length - 1 && (
            <div className="flex items-center justify-center text-muted-foreground">
              <ChevronRightIcon className="size-5 rotate-90 lg:rotate-0" />
            </div>
          )}
        </div>
      ))}
    </div>
  )
}

function Waiting() {
  const [picked, setPicked] = useState<string[]>(
    WAITING.filter((w) => !("blocked" in w && w.blocked)).map((w) => w.id)
  )
  const toggle = (id: string, on: boolean) =>
    setPicked((p) => (on ? [...p, id] : p.filter((x) => x !== id)))
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          Waiting to promote <Pill>develop → staging</Pill>
        </CardTitle>
        <CardDescription>
          Promote a set of intents, not “merge everything”. gittem cherry-picks
          or merges and reruns staging's checks.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <div className="flex flex-col divide-y rounded-lg border">
          {WAITING.map((w) => {
            const blocked = "blocked" in w && w.blocked
            return (
              <label
                key={w.id}
                className={cn(
                  "flex items-center gap-3 px-3 py-2 text-sm",
                  blocked ? "opacity-60" : "cursor-pointer hover:bg-muted/40"
                )}
              >
                <Checkbox
                  checked={picked.includes(w.id)}
                  disabled={blocked}
                  onCheckedChange={(v) => toggle(w.id, Boolean(v))}
                />
                <Mono className="w-14 shrink-0 text-xs text-muted-foreground">
                  {w.id}
                </Mono>
                <span className="min-w-0 flex-1 truncate font-medium">
                  {w.title}
                </span>
                <RiskBadge risk={w.risk} />
                <span className="hidden w-20 text-right font-mono text-xs whitespace-nowrap text-muted-foreground tabular-nums md:inline">
                  {w.commits} {w.commits === 1 ? "commit" : "commits"}
                </span>
                <span
                  className={cn(
                    "hidden w-48 truncate text-right text-xs md:inline",
                    blocked ? "text-destructive" : "text-muted-foreground"
                  )}
                >
                  {w.checks}
                </span>
              </label>
            )
          })}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <SoonButton feature="Environment diffs">
            Diff develop ↔ staging
          </SoonButton>
          <Button
            className="ml-auto"
            disabled={picked.length === 0}
            onClick={() => soon("One-step promotion")}
          >
            <GitMergeIcon /> Promote {picked.length}{" "}
            {picked.length === 1 ? "intent" : "intents"} to staging
          </Button>
        </div>
      </CardContent>
    </Card>
  )
}

function FlagBar({
  value,
  tone,
}: {
  value: number
  tone: "default" | "destructive"
}) {
  const steps = [1, 10, 50]
  return (
    <div className="relative h-1.5 w-full overflow-hidden rounded-full bg-muted">
      <div
        className={cn(
          "absolute inset-y-0 left-0 rounded-full",
          tone === "destructive" ? "bg-destructive/60" : "bg-foreground/75"
        )}
        style={{ width: `${Math.max(value, 0.8)}%` }}
      />
      {steps.map((s) => (
        <span
          key={s}
          className="absolute inset-y-0 w-px bg-background"
          style={{ left: `${s}%` }}
        />
      ))}
    </div>
  )
}

function Flags() {
  return (
    <div className="flex flex-col gap-3">
      <SectionTitle
        right={
          <SoonButton size="sm" feature="Feature flags">
            New flag
          </SoonButton>
        }
      >
        Feature flags
      </SectionTitle>
      <Card className="gap-0 py-0">
        {FLAGS.map((f) => {
          const rb = f.guard === "rolled back"
          return (
            <div
              key={f.key}
              className="grid items-center gap-x-4 gap-y-1.5 border-b px-4 py-3 last:border-0 md:grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)_minmax(0,1.2fr)]"
            >
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <FlagIcon className="size-3.5 text-muted-foreground" />
                  <Mono className="truncate text-[13px] font-medium">
                    {f.key}
                  </Mono>
                </div>
                <div className="mt-0.5 flex items-center gap-2 text-[11px] text-muted-foreground">
                  <Link
                    to={`/intents/${f.intent}`}
                    className="font-mono hover:text-foreground"
                  >
                    {f.intent}
                  </Link>
                  <span>·</span>
                  <span>{f.provider}</span>
                </div>
              </div>
              <div className="flex flex-col gap-1">
                <div className="flex items-center justify-between text-[11px] text-muted-foreground">
                  <span className="truncate">{f.stage}</span>
                  <span className="font-mono text-foreground tabular-nums">
                    {f.rollout}%
                  </span>
                </div>
                <FlagBar
                  value={f.rollout}
                  tone={rb ? "destructive" : "default"}
                />
              </div>
              <div className="flex items-center gap-2 text-xs">
                <Pill
                  className={cn(
                    f.guard === "advancing" &&
                      "border-success/30 bg-success/10 text-success",
                    f.guard === "watching" && "text-foreground",
                    rb &&
                      "border-destructive/30 bg-destructive/10 text-destructive"
                  )}
                >
                  {rb && <Undo2Icon className="mr-1 size-3" />}
                  {f.guard}
                </Pill>
                <span className="min-w-0 truncate text-muted-foreground">
                  {f.detail}
                </span>
              </div>
            </div>
          )
        })}
      </Card>
      <div className="grid gap-3 md:grid-cols-2">
        {STALE_FLAGS.map((s) => (
          <div
            key={s.key}
            className="flex items-start gap-3 rounded-xl border border-dashed px-4 py-3"
          >
            <SparklesIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
            <div className="min-w-0 flex-1 text-sm">
              <div>
                Stale flag <Mono className="font-medium">{s.key}</Mono>
              </div>
              <div className="text-xs text-muted-foreground">{s.detail}</div>
            </div>
            <SoonButton size="sm" feature="Flag cleanup intents">
              {s.action}
            </SoonButton>
          </div>
        ))}
      </div>
      <div className="text-[11px] text-muted-foreground">
        Providers: LaunchDarkly, Statsig, Unleash, Flagsmith, PostHog, Vercel
        Flags and OpenFeature through the integration SDK, or gittem's own
        simple provider. Guarded rollouts use the same error-rate and SLO
        signals as deploys.
      </div>
    </div>
  )
}

export function PromotionPage() {
  return (
    <Page>
      <PageHeader
        icon={GitMergeIcon}
        title="Promotion & Flags"
        badge={<PreviewBadge />}
        description="Branch-per-environment as a first-class workflow: see what's in each environment, promote a chosen set of intents in one step, let hotfixes flow back, and reset develop on a schedule. Trunk-based teams get the same model with flags."
        actions={
          <SoonButton feature="Editing .gittem/environments.yaml">
            Edit environments.yaml
          </SoonButton>
        }
      />
      <PreviewBanner>
        The chain is declared in <Mono>.gittem/environments.yaml</Mono> with
        each environment's branch, deploy target and data.
      </PreviewBanner>

      <SectionTitle>Environment branches</SectionTitle>
      <EnvChain />

      <div className="grid gap-6 xl:grid-cols-[1fr_400px]">
        <Waiting />
        <Card className="self-start">
          <CardHeader>
            <CardTitle>Gates · staging → production</CardTitle>
          </CardHeader>
          <CardContent className="flex flex-col gap-2.5">
            {GATES.map((g) => (
              <div key={g.name} className="flex items-start gap-2.5 text-sm">
                <CheckIcon status={g.status} className="mt-0.5" />
                <div className="min-w-0">
                  <div className="font-medium">{g.name}</div>
                  <div className="text-xs text-muted-foreground">
                    {g.detail}
                  </div>
                </div>
              </div>
            ))}
          </CardContent>
        </Card>
      </div>

      <div className="grid gap-6 lg:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <WrenchIcon className="size-4 text-muted-foreground" /> Hotfix
              flowing back
            </CardTitle>
            <CardDescription>
              <Mono>{HOTFIX.id}</Mono> · {HOTFIX.title} · made on {HOTFIX.on} at{" "}
              <Mono>{HOTFIX.commit}</Mono>
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-2">
            <div className="flex items-center gap-2 text-xs text-muted-foreground">
              <Pill>production</Pill>
              <ArrowRightIcon className="size-3" />
              <Pill>staging</Pill>
              <ArrowRightIcon className="size-3" />
              <Pill>develop</Pill>
            </div>
            {HOTFIX.backports.map((b) => (
              <div
                key={b.env}
                className="flex items-center gap-3 rounded-lg border px-3 py-2 text-sm"
              >
                <CheckIcon
                  status={b.status === "merged" ? "pass" : "pending"}
                />
                <span className="w-16 font-medium">{b.env}</span>
                <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
                  {b.detail}
                </span>
                <Pill>{b.status}</Pill>
              </div>
            ))}
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <CalendarClockIcon className="size-4 text-muted-foreground" />{" "}
              Scheduled reset
            </CardTitle>
            <CardDescription>
              <Mono>{RESET.branch}</Mono> resets from <Mono>{RESET.from}</Mono>{" "}
              every {RESET.every} · next:{" "}
              <span className="text-foreground">{RESET.next}</span>
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-3">
            <div className="rounded-lg border border-warning/30 bg-warning/[0.06] px-3 py-2 text-sm">
              <div className="font-medium">
                {RESET.lost.length} changes would be lost:{" "}
                {RESET.lost.map((l) => l.id).join(", ")}. Keep?
              </div>
              <div className="mt-1.5 flex flex-col gap-1">
                {RESET.lost.map((l) => (
                  <div key={l.id} className="flex items-center gap-2 text-xs">
                    <Mono className="text-muted-foreground">{l.id}</Mono>
                    <span>{l.title}</span>
                    <span className="ml-auto text-muted-foreground">
                      {l.note}
                    </span>
                  </div>
                ))}
              </div>
            </div>
            <div className="flex flex-wrap gap-2">
              <Button
                size="sm"
                onClick={() =>
                  soon("Re-applying changes after a scheduled reset")
                }
              >
                Keep both · re-apply after reset
              </Button>
              <SoonButton size="sm" feature="Scheduled branch resets">
                Let them go
              </SoonButton>
              <SoonButton
                size="sm"
                variant="ghost"
                feature="Scheduled branch resets"
              >
                Change schedule
              </SoonButton>
            </div>
          </CardContent>
        </Card>
      </div>

      <Flags />
    </Page>
  )
}
