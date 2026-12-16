import { Link } from "react-router"
import {
  CopyIcon,
  FlameIcon,
  GaugeIcon,
  MailIcon,
  RssIcon,
  TrendingUpIcon,
} from "lucide-react"

import { Avatar, Pill } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader } from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  SoonButton,
} from "@/components/app/preview"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { cn } from "@/lib/utils"
import { CHANGE_FEED, DIGEST, HEALTH } from "@/mock/quality"

function Sparkline({ values }: { values: number[] }) {
  const w = 240
  const h = 56
  const min = Math.min(...values) - 2
  const max = Math.max(...values) + 1
  const pts = values.map(
    (v, i) =>
      [
        (i / (values.length - 1)) * w,
        h - ((v - min) / (max - min)) * h,
      ] as const
  )
  const d = pts
    .map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`)
    .join(" ")
  const last = pts[pts.length - 1]
  return (
    <svg viewBox={`0 0 ${w} ${h}`} className="h-14 w-full overflow-visible">
      <path
        d={`${d} L${w},${h} L0,${h} Z`}
        fill="var(--primary)"
        fillOpacity={0.12}
      />
      <path
        d={d}
        fill="none"
        stroke="var(--primary)"
        strokeWidth={2}
        strokeLinejoin="round"
      />
      <circle cx={last[0]} cy={last[1]} r={3.5} fill="var(--primary)" />
    </svg>
  )
}

export function HealthPage() {
  return (
    <Page>
      <PageHeader
        icon={GaugeIcon}
        title="Review & Health"
        badge={<PreviewBadge />}
        description="People review less line by line, so the platform guarantees more: health ratchets that changes can't regress, duplicate and complexity checks, and a feed of what's changing."
        actions={
          <SoonButton feature="Architecture diff">
            <TrendingUpIcon /> Architecture diff
          </SoonButton>
        }
      />
      <PreviewBanner stage={1}>
        Static checks for duplication and complexity run locally first, then
        gate intents in stage 2.
      </PreviewBanner>

      <div className="grid gap-6 lg:grid-cols-[320px_1fr]">
        <Card>
          <CardHeader>
            <CardDescription>Codebase health · acme/api</CardDescription>
            <CardTitle className="flex items-baseline gap-2 text-5xl font-semibold tracking-tight">
              {HEALTH.score}
              <span className="text-base font-medium text-success">
                +{HEALTH.delta}
              </span>
            </CardTitle>
          </CardHeader>
          <CardContent className="flex flex-col gap-3">
            <Sparkline values={HEALTH.trend} />
            <div className="text-xs text-muted-foreground">
              12 weeks. Auto-merge requires no regression on any ratchet.
            </div>
          </CardContent>
        </Card>
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="pl-4">Ratchet</TableHead>
                <TableHead className="text-right">Now</TableHead>
                <TableHead className="text-right">Limit</TableHead>
                <TableHead className="text-right">7d</TableHead>
                <TableHead className="pr-4 text-right">Status</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {HEALTH.ratchets.map((r) => (
                <TableRow key={r.name}>
                  <TableCell className="pl-4">{r.name}</TableCell>
                  <TableCell className="text-right font-mono">
                    {r.value}
                  </TableCell>
                  <TableCell className="text-right font-mono text-muted-foreground">
                    {r.baseline}
                  </TableCell>
                  <TableCell className="text-right font-mono text-xs text-muted-foreground">
                    {r.delta}
                  </TableCell>
                  <TableCell className="pr-4 text-right">
                    <Pill
                      className={cn(
                        r.status === "ok" && "border-success/30 text-success",
                        r.status === "at limit" &&
                          "border-warning/30 text-warning",
                        r.status === "breach" &&
                          "border-destructive/30 text-destructive"
                      )}
                    >
                      {r.status}
                    </Pill>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
      </div>

      <div className="grid gap-6 lg:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <CopyIcon className="size-4 text-primary" /> Duplicate code
            </CardTitle>
            <CardDescription>
              Across files and repos. Agents are told live when they
              re-implement something.
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-2">
            {HEALTH.duplicates.map((d) => (
              <div key={d.a} className="rounded-lg border p-3">
                <div className="flex items-center justify-between gap-2">
                  <div className="min-w-0 font-mono text-xs">
                    <div className="truncate">{d.a}</div>
                    <div className="truncate text-muted-foreground">
                      ≈ {d.b}
                    </div>
                  </div>
                  <span className="text-lg font-semibold text-warning tabular-nums">
                    {d.similarity}%
                  </span>
                </div>
                <div className="mt-1.5 text-xs text-muted-foreground">
                  {d.note}
                </div>
              </div>
            ))}
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <FlameIcon className="size-4 text-primary" /> Hotspots
            </CardTitle>
            <CardDescription>
              High churn × high complexity, last 30 days.
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-2">
            {HEALTH.hotspots.map((h) => (
              <Link
                key={h.path}
                to={`/code?tab=files&file=${encodeURIComponent(h.path)}`}
                className="flex items-center gap-3 rounded-lg border p-3 hover:border-primary/40"
              >
                <Mono className="min-w-0 flex-1 truncate text-xs">
                  {h.path}
                </Mono>
                <span className="text-xs text-muted-foreground">
                  churn {h.churn}
                </span>
                <span className="text-xs text-muted-foreground">
                  cx {h.complexity}
                </span>
                <Avatar
                  name={h.owner}
                  agent={h.owner.includes("-")}
                  className="size-5 text-[9px]"
                />
              </Link>
            ))}
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <RssIcon className="size-4 text-primary" /> Change feed ·
              payments/, orders/
            </CardTitle>
          </CardHeader>
          <CardContent className="flex flex-col divide-y">
            {CHANGE_FEED.map((c) => (
              <div
                key={c.what}
                className="flex items-center gap-2.5 py-2 text-sm"
              >
                <Avatar
                  name={c.who}
                  agent={c.kind === "agent"}
                  className="size-5 text-[9px]"
                />
                <span className="min-w-0 flex-1">
                  <Mono className="text-xs">{c.who}</Mono>{" "}
                  <span className="text-muted-foreground">{c.what}</span>
                </span>
                <Link
                  to={`/intents/${c.intent}`}
                  className="font-mono text-xs text-primary"
                >
                  {c.intent}
                </Link>
                <span className="w-16 text-right text-xs text-muted-foreground">
                  {c.at}
                </span>
              </div>
            ))}
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <MailIcon className="size-4 text-primary" /> This week's digest
            </CardTitle>
            <CardDescription>
              Delivered to the app, Slack or email.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <ul className="flex list-disc flex-col gap-1.5 pl-5 text-sm">
              {DIGEST.map((d) => (
                <li key={d}>{d}</li>
              ))}
            </ul>
          </CardContent>
        </Card>
      </div>
    </Page>
  )
}
