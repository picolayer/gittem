import { Link } from "react-router"
import { ActivityIcon, BotIcon, Code2Icon, UndoIcon } from "lucide-react"

import { Pill } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader } from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  soon,
  SoonButton,
} from "@/components/app/preview"
import { StatusDot } from "@/components/app/status"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { cn } from "@/lib/utils"
import { OBS_ERROR, OBS_LOGS, UPTIME } from "@/mock/ship"

export function ObservabilityPage() {
  const e = OBS_ERROR
  return (
    <Page>
      <PageHeader
        icon={ActivityIcon}
        title="Observability"
        badge={<PreviewBadge />}
        description="Errors, logs, traces and metrics from Sentry, BetterStack, Datadog and others, linked to the symbol, the intent and the deploy that caused them, and visible to agents."
        actions={
          <SoonButton feature="Fix with agent">
            <BotIcon /> Fix with agent
          </SoonButton>
        }
      />
      <PreviewBanner>
        Escape tracking records which review layer missed a production bug.
      </PreviewBanner>
      <div className="grid gap-6 xl:grid-cols-[1fr_340px]">
        <Card>
          <CardHeader>
            <div className="flex flex-wrap items-center gap-2">
              <Pill className="text-chart-4">{e.source}</Pill>
              <Pill>{e.events.toLocaleString()} events</Pill>
              <Pill>{e.users} users</Pill>
              <span className="text-xs text-muted-foreground">
                {e.first} – {e.last}
              </span>
            </div>
            <CardTitle className="font-mono text-base">{e.title}</CardTitle>
            <CardDescription className="flex flex-wrap items-center gap-2">
              introduced by deploy{" "}
              <span className="text-foreground">{e.deploy}</span> ·
              <Link
                to={`/intents/${e.intent}`}
                className="font-mono text-primary"
              >
                {e.intent}
              </Link>
              ·{" "}
              <span className="flex items-center gap-1 text-destructive">
                <UndoIcon className="size-3.5" /> auto-rolled back
              </span>
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-1">
            <div className="mb-1 text-xs font-semibold tracking-wider text-muted-foreground uppercase">
              Stack, mapped to the code graph
            </div>
            {e.frames.map((f) => (
              <div
                key={f.fn}
                className={cn(
                  "flex items-center gap-3 rounded-lg border px-3 py-2",
                  !f.inApp && "opacity-55"
                )}
              >
                <Mono className="min-w-0 flex-1 truncate text-[13px]">
                  {f.fn}
                </Mono>
                <Mono className="truncate text-xs text-muted-foreground">
                  {f.path}
                </Mono>
                {f.symbol ? (
                  <Link
                    to={`/code?tab=symbols&q=${encodeURIComponent(f.fn.split("::").pop() ?? "")}`}
                    className="flex items-center gap-1 rounded-md bg-primary/10 px-1.5 py-0.5 text-[11px] text-primary"
                  >
                    <Code2Icon className="size-3" /> symbol
                  </Link>
                ) : (
                  <span className="w-[62px]" />
                )}
              </div>
            ))}
            <div className="mt-3 text-xs font-semibold tracking-wider text-muted-foreground uppercase">
              Correlated logs
            </div>
            <div className="rounded-xl border border-term-border bg-term p-3 font-mono text-[12px] leading-relaxed text-neutral-300">
              {OBS_LOGS.map((l, i) => (
                <div key={i} className="flex gap-3">
                  <span className="text-neutral-600">{l.t}</span>
                  <span
                    className={cn(
                      "w-11",
                      l.lvl === "error"
                        ? "text-rose-400/90"
                        : l.lvl === "warn"
                          ? "text-amber-300/90"
                          : "text-neutral-500"
                    )}
                  >
                    {l.lvl}
                  </span>
                  <span className="w-24 text-neutral-500">{l.src}</span>
                  <span className="min-w-0 flex-1 text-neutral-200">
                    {l.msg}
                  </span>
                </div>
              ))}
            </div>
          </CardContent>
        </Card>
        <div className="flex flex-col gap-4">
          <Card>
            <CardHeader>
              <CardTitle>Uptime · BetterStack</CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-2">
              {UPTIME.map((u) => (
                <div key={u.name} className="flex items-center gap-2 text-sm">
                  <StatusDot
                    tone={u.status === "up" ? "success" : "warning"}
                    pulse
                  />
                  <Mono className="flex-1">{u.name}</Mono>
                  <span className="font-mono text-xs text-muted-foreground">
                    {u.uptime}
                  </span>
                </div>
              ))}
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle>Escape report</CardTitle>
              <CardDescription>Which review layer missed this?</CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-2 text-sm">
              {[
                ["Deterministic gates", "no load test for worker concurrency"],
                ["Performance reviewer", "flagged pool size, waived by human"],
                ["Human review", "approved"],
              ].map(([l, d]) => (
                <div key={l} className="rounded-lg border px-3 py-2">
                  <div className="font-medium">{l}</div>
                  <div className="text-xs text-muted-foreground">{d}</div>
                </div>
              ))}
              <button
                onClick={() => soon("Escape tracking")}
                className="text-left text-xs text-primary hover:underline"
              >
                Lesson M-275 recorded in memory →
              </button>
            </CardContent>
          </Card>
        </div>
      </div>
    </Page>
  )
}
