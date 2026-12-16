import { useMemo, useState } from "react"
import { Link } from "react-router"
import {
  BotIcon,
  EyeOffIcon,
  LockKeyholeIcon,
  RadioTowerIcon,
  SearchIcon,
  SendIcon,
} from "lucide-react"

import { Avatar, Pill, Segmented } from "@/components/app/mock-ui"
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
import { cn } from "@/lib/utils"
import {
  AGENT_GRANTS,
  AGENT_QUERY,
  LOGS,
  METRICS,
  REDACTION,
  TELEMETRY_SOURCES,
  type Level,
} from "@/mock/telemetry"

const LEVELS = ["all", "info", "warn", "error"] as const
const RELEASES = ["all", "2.4.0", "2.3.4", "1.38.2"] as const
const DEVICES = ["all", ...Array.from(new Set(LOGS.map((l) => l.device)))]

const LEVEL_CLS: Record<Level, string> = {
  debug: "text-muted-foreground",
  info: "text-muted-foreground",
  warn: "text-warning",
  error: "text-destructive",
}

function Spark({ series, tone }: { series: readonly number[]; tone: string }) {
  const w = 160
  const h = 36
  const min = Math.min(...series)
  const max = Math.max(...series)
  const span = max - min || 1
  const d = series
    .map(
      (v, i) =>
        `${i ? "L" : "M"}${((i / (series.length - 1)) * w).toFixed(1)},${(3 + (1 - (v - min) / span) * (h - 6)).toFixed(1)}`
    )
    .join(" ")
  const color =
    tone === "destructive"
      ? "var(--destructive)"
      : tone === "warning"
        ? "var(--warning)"
        : tone === "success"
          ? "var(--success)"
          : "var(--primary)"
  return (
    <svg
      viewBox={`0 0 ${w} ${h}`}
      className="h-9 w-full overflow-visible"
      preserveAspectRatio="none"
      aria-hidden
    >
      <path d={`${d} L${w},${h} L0,${h} Z`} fill={color} fillOpacity={0.07} />
      <path
        d={d}
        fill="none"
        stroke={color}
        strokeWidth={1.5}
        strokeLinejoin="round"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  )
}

function Sources() {
  const groups = ["Devices", "Services", "Providers"] as const
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <RadioTowerIcon className="size-4 text-muted-foreground" /> Sources
        </CardTitle>
        <CardDescription>
          Connected through integrations. Agents query them with one interface.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        {groups.map((g) => (
          <div key={g} className="flex flex-col gap-1">
            <div className="text-[11px] font-medium text-muted-foreground">
              {g}
            </div>
            {TELEMETRY_SOURCES.filter((s) => s.group === g).map((s) => (
              <div
                key={s.name}
                className="flex items-start gap-2.5 rounded-md px-1 py-1"
              >
                <StatusDot
                  className="mt-1.5"
                  tone={s.status.startsWith("lagging") ? "warning" : "success"}
                />
                <div className="min-w-0 flex-1">
                  <div className="flex items-center justify-between gap-2 text-sm">
                    <span className="truncate font-medium">{s.name}</span>
                    <span className="shrink-0 text-[11px] text-muted-foreground">
                      {s.status}
                    </span>
                  </div>
                  <div className="truncate text-[11px] text-muted-foreground">
                    {s.via} · {s.detail}
                  </div>
                </div>
              </div>
            ))}
          </div>
        ))}
        <SoonButton size="sm" feature="Adding telemetry sources">
          Add source
        </SoonButton>
      </CardContent>
    </Card>
  )
}

function LogStream({
  cited,
  onClear,
}: {
  cited: Set<string>
  onClear: () => void
}) {
  const [level, setLevel] = useState<(typeof LEVELS)[number]>("all")
  const [release, setRelease] = useState<(typeof RELEASES)[number]>("all")
  const [device, setDevice] = useState("all")
  const rows = useMemo(
    () =>
      LOGS.filter(
        (l) =>
          (cited.size === 0 || cited.has(l.id)) &&
          (level === "all" || l.level === level) &&
          (release === "all" || l.release === release) &&
          (device === "all" || l.device === device)
      ),
    [cited, level, release, device]
  )
  return (
    <Card className="gap-0 py-0">
      <div className="flex flex-wrap items-center gap-2 border-b px-4 py-2.5">
        <span className="mr-auto text-sm font-medium">Log stream</span>
        <Segmented value={level} options={LEVELS} onChange={setLevel} />
        <Segmented value={release} options={RELEASES} onChange={setRelease} />
      </div>
      <div className="flex flex-wrap items-center gap-1.5 border-b px-4 py-2">
        {DEVICES.map((d) => (
          <button
            key={d}
            type="button"
            onClick={() => setDevice(d)}
            className={cn(
              "rounded-md border px-2 py-0.5 font-mono text-[11px] text-muted-foreground transition-colors hover:bg-muted hover:text-foreground",
              d === device && "border-foreground/25 bg-muted text-foreground"
            )}
          >
            {d}
          </button>
        ))}
        {cited.size > 0 && (
          <button
            type="button"
            onClick={onClear}
            className="ml-auto rounded-md border border-dashed px-2 py-0.5 text-[11px] text-foreground hover:bg-muted"
          >
            showing {cited.size} cited lines · clear
          </button>
        )}
      </div>
      <div className="gm-scroll max-h-[360px] overflow-auto py-1 font-mono text-[11.5px] leading-6">
        {rows.length === 0 && (
          <div className="px-4 py-6 text-center font-sans text-xs text-muted-foreground">
            No lines match these filters.
          </div>
        )}
        {rows.map((l) => (
          <div
            key={l.id}
            className={cn(
              "flex gap-3 px-4 whitespace-nowrap hover:bg-muted/40",
              cited.has(l.id) && "bg-foreground/[0.04]"
            )}
          >
            <span className="shrink-0 text-muted-foreground/70">{l.at}</span>
            <span className={cn("w-10 shrink-0 uppercase", LEVEL_CLS[l.level])}>
              {l.level}
            </span>
            <span className="w-20 shrink-0 truncate">{l.device}</span>
            <span className="w-12 shrink-0 text-muted-foreground">
              {l.release}
            </span>
            <span className="w-16 shrink-0 truncate text-muted-foreground">
              {l.unit}
            </span>
            <span className="min-w-0 truncate text-foreground/85" title={l.msg}>
              {l.msg}
            </span>
          </div>
        ))}
      </div>
      <div className="border-t px-4 py-2 text-[11px] text-muted-foreground">
        Live tail from the fleet agent, Kubernetes and Datadog, merged by
        timestamp. Secrets and PII are redacted at the source.
      </div>
    </Card>
  )
}

function AgentQuery({ onCite }: { onCite: (ids: string[]) => void }) {
  const lines = LOGS.filter((l) => AGENT_QUERY.cites.includes(l.id))
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <BotIcon className="size-4 text-muted-foreground" /> Ask an agent
        </CardTitle>
        <CardDescription>
          Agents answer from logs and metrics they're allowed to read, and cite
          the lines.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <div className="flex items-center gap-2 rounded-lg border px-3 py-2 text-sm">
          <SearchIcon className="size-4 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">
            {AGENT_QUERY.question}
          </span>
          <Button
            size="xs"
            variant="ghost"
            onClick={() => soon("Asking agents about telemetry", 3)}
          >
            <SendIcon />
          </Button>
        </div>
        <div className="flex items-start gap-2.5">
          <Avatar name={AGENT_QUERY.agent} agent />
          <div className="min-w-0 flex-1 text-sm">
            <div className="flex items-center gap-2 text-xs text-muted-foreground">
              <Mono className="font-medium text-foreground">
                {AGENT_QUERY.agent}
              </Mono>{" "}
              · scanned {AGENT_QUERY.scanned}
            </div>
            <div className="mt-1.5 flex flex-col gap-2 text-[13px] leading-relaxed">
              {AGENT_QUERY.answer.map((p) => (
                <p key={p}>{p}</p>
              ))}
            </div>
          </div>
        </div>
        <div className="overflow-hidden rounded-lg border">
          <div className="flex items-center justify-between border-b bg-muted/40 px-3 py-1 text-[11px] text-muted-foreground">
            <span>Cited lines · {lines.length}</span>
            <button
              type="button"
              className="hover:text-foreground"
              onClick={() => onCite(AGENT_QUERY.cites)}
            >
              Show in stream
            </button>
          </div>
          {lines.map((l, i) => (
            <div
              key={l.id}
              className="flex gap-2 px-3 font-mono text-[11px] leading-6 whitespace-nowrap"
            >
              <span className="text-muted-foreground/70">[{i + 1}]</span>
              <span className="w-16 shrink-0 truncate">{l.device}</span>
              <span
                className={cn(
                  "min-w-0 truncate",
                  LEVEL_CLS[l.level] === "text-muted-foreground"
                    ? "text-foreground/80"
                    : LEVEL_CLS[l.level]
                )}
              >
                {l.msg}
              </span>
            </div>
          ))}
        </div>
        <div className="flex flex-wrap gap-2">
          <SoonButton size="sm" feature="Opening intents from agent findings">
            Open INT-163
          </SoonButton>
          <Button size="sm" variant="outline" render={<Link to="/releases" />}>
            Back to rollout
          </Button>
        </div>
      </CardContent>
    </Card>
  )
}

function AgentAccess() {
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <LockKeyholeIcon className="size-4 text-muted-foreground" /> Agent
          access
        </CardTitle>
        <CardDescription>
          Scoped, time-boxed grants. Nothing is readable by default.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <div className="flex flex-col divide-y rounded-lg border">
          {AGENT_GRANTS.map((g) => (
            <div key={g.agent} className="flex items-start gap-2.5 px-3 py-2">
              <Avatar name={g.agent} agent className="mt-0.5" />
              <div className="min-w-0 flex-1">
                <div className="flex items-center justify-between gap-2">
                  <Mono className="text-xs font-medium">{g.agent}</Mono>
                  <span className="font-mono text-[11px] text-muted-foreground tabular-nums">
                    {g.reads} reads/7d
                  </span>
                </div>
                <div className="text-xs">{g.scope}</div>
                <div className="mt-0.5 flex flex-wrap gap-1.5">
                  <Pill>{g.limit}</Pill>
                  <Pill>{g.ttl}</Pill>
                </div>
              </div>
            </div>
          ))}
        </div>
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center gap-1.5 text-[11px] font-medium text-muted-foreground">
            <EyeOffIcon className="size-3.5" /> Redaction & audit
          </div>
          {REDACTION.map((r) => (
            <div key={r} className="text-xs text-foreground/85">
              · {r}
            </div>
          ))}
        </div>
        <SoonButton size="sm" feature="Granting agents telemetry access">
          New grant
        </SoonButton>
      </CardContent>
    </Card>
  )
}

export function TelemetryPage() {
  const [cited, setCited] = useState<Set<string>>(() => new Set())
  return (
    <Page>
      <PageHeader
        icon={RadioTowerIcon}
        title="Devices & Logs"
        badge={<PreviewBadge />}
        description="Agents read logs and metrics from deployed services and devices through integrations: scoped per agent, redacted, and every read audited. Debug a robot in the field the same way you debug a test."
      />
      <PreviewBanner stage={3}>
        Sources are integrations (fleet agent, Mender, Kubernetes, Datadog,
        Loki, CloudWatch, Sentry). Agents reach them through gittem's MCP tools
        with the same grants locally and in the cloud.
      </PreviewBanner>

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        {METRICS.map((m) => (
          <div
            key={m.name}
            className="flex flex-col gap-1.5 rounded-xl border bg-card p-4"
          >
            <div className="flex items-center justify-between text-xs font-medium text-muted-foreground">
              {m.name}
              <span className="font-normal">last 15 min</span>
            </div>
            <div className="text-2xl font-semibold tracking-tight tabular-nums">
              {m.value}
              <span className="ml-1 text-sm font-normal text-muted-foreground">
                {m.unit}
              </span>
            </div>
            <Spark series={m.series} tone={m.tone} />
            <div
              className={cn(
                "text-xs",
                m.tone === "destructive"
                  ? "text-destructive"
                  : m.tone === "warning"
                    ? "text-warning"
                    : m.tone === "success"
                      ? "text-success"
                      : "text-muted-foreground"
              )}
            >
              {m.delta}
            </div>
          </div>
        ))}
      </div>

      <div className="grid gap-6 xl:grid-cols-[1fr_400px]">
        <div className="flex min-w-0 flex-col gap-6">
          <LogStream cited={cited} onClear={() => setCited(new Set())} />
          <AgentQuery onCite={(ids) => setCited(new Set(ids))} />
        </div>
        <div className="flex flex-col gap-6">
          <AgentAccess />
          <Sources />
        </div>
      </div>
      <SectionTitle>
        Related:{" "}
        <Link to="/releases" className="text-foreground hover:underline">
          rollout of robot-fw 2.4.0
        </Link>{" "}
        ·{" "}
        <Link to="/observability" className="text-foreground hover:underline">
          Observability
        </Link>
      </SectionTitle>
    </Page>
  )
}
