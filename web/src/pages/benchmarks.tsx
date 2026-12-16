import { Link } from "react-router"
import {
  BotIcon,
  CheckCircle2Icon,
  CpuIcon,
  GitCompareIcon,
  Loader2Icon,
  OctagonAlertIcon,
  PinIcon,
  PlayIcon,
  TimerIcon,
  TrendingDownIcon,
  TrendingUpIcon,
} from "lucide-react"

import { Avatar, Pill } from "@/components/app/mock-ui"
import {
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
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
import {
  BENCH_HARDWARE,
  BENCH_RESULTS,
  BENCH_SUITES,
  BENCH_VARIANTS,
  PERF_FIXES,
  type BenchResult,
} from "@/mock/benchmarks"

/** Percent change of head vs main. Positive = slower (all metrics here are lower-is-better). */
function delta(r: BenchResult) {
  return ((r.head - r.main) / r.main) * 100
}

/** Small inline trend: commits on main, then the intent head as the last point. */
function TrendSpark({ r }: { r: BenchResult }) {
  const w = 120
  const h = 28
  const v = r.trend
  const min = Math.min(...v)
  const max = Math.max(...v)
  const span = max - min || 1
  const pts = v.map(
    (x, i) =>
      [(i / (v.length - 1)) * w, 3 + (1 - (x - min) / span) * (h - 6)] as const
  )
  const mainPts = pts.slice(0, -1)
  const d = mainPts
    .map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`)
    .join(" ")
  const [lx, ly] = mainPts[mainPts.length - 1]
  const [hx, hy] = pts[pts.length - 1]
  const dl = delta(r)
  const color =
    dl > r.threshold
      ? "var(--destructive)"
      : dl < -r.threshold
        ? "var(--success)"
        : "var(--muted-foreground)"
  // Threshold band around main's latest value.
  const bandTop =
    3 + (1 - (r.main * (1 + r.threshold / 100) - min) / span) * (h - 6)
  const bandBottom =
    3 + (1 - (r.main * (1 - r.threshold / 100) - min) / span) * (h - 6)
  return (
    <svg
      viewBox={`0 0 ${w} ${h}`}
      className="h-7 w-[120px] overflow-visible"
      aria-hidden
    >
      <rect
        x={0}
        y={Math.max(0, Math.min(bandTop, bandBottom))}
        width={w}
        height={Math.min(h, Math.abs(bandBottom - bandTop))}
        fill="var(--muted-foreground)"
        fillOpacity={0.08}
      />
      <path
        d={d}
        fill="none"
        stroke="var(--primary)"
        strokeOpacity={0.7}
        strokeWidth={1.5}
        strokeLinejoin="round"
      />
      <path
        d={`M${lx},${ly} L${hx},${hy}`}
        fill="none"
        stroke={color}
        strokeWidth={1.5}
        strokeDasharray="3 2"
      />
      <circle cx={hx} cy={hy} r={2.5} fill={color} />
    </svg>
  )
}

function DeltaPill({ r }: { r: BenchResult }) {
  const d = delta(r)
  const worse = d > r.threshold
  const better = d < -r.threshold
  const Icon = d >= 0 ? TrendingUpIcon : TrendingDownIcon
  return (
    <Pill
      className={cn(
        "gap-1 font-mono",
        worse && "border-destructive/30 bg-destructive/10 text-destructive",
        better && "border-success/30 bg-success/10 text-success"
      )}
    >
      <Icon className="size-3" />
      {d >= 0 ? "+" : ""}
      {d.toFixed(1)}%
    </Pill>
  )
}

export function BenchmarksPage() {
  const regressions = BENCH_RESULTS.filter((r) => delta(r) > r.threshold)
  const blocking = regressions.filter((r) => r.blocks)
  const improvements = BENCH_RESULTS.filter((r) => delta(r) < -r.threshold)
  const totalBenches = BENCH_SUITES.reduce((a, s) => a + s.benches, 0)
  const tools = new Set(BENCH_SUITES.map((s) => s.tool)).size
  const top = blocking[0]
  const maxVariant = Math.max(
    ...BENCH_VARIANTS.rows.map((r) => r.value),
    BENCH_VARIANTS.baseline
  )

  return (
    <Page>
      <PageHeader
        icon={TimerIcon}
        title="Benchmarks"
        badge={<PreviewBadge />}
        description="Benchmarks as part of the dev loop, not a quarterly chore. Every intent runs the suites it touches on pinned hardware, compares against main, and blocks merges on real regressions."
        actions={
          <>
            <SoonButton feature="Benchmark suite setup">Add suite</SoonButton>
            <SoonButton
              feature="Running benchmarks on pinned nodes"
              variant="default"
              stage={1}
            >
              <PlayIcon /> Run on bench-1
            </SoonButton>
          </>
        }
      />
      <PreviewBanner stage={1}>
        Suites run as ordinary gittem jobs, so <Mono>cargo bench</Mono>,{" "}
        <Mono>vitest bench</Mono> or <Mono>k6</Mono> work the same on your
        laptop and on a dedicated bench node.
      </PreviewBanner>

      {top && (
        <div className="flex flex-wrap items-center gap-3 rounded-xl border border-destructive/30 bg-destructive/[0.06] px-4 py-3 text-sm">
          <OctagonAlertIcon className="size-4 shrink-0 text-destructive" />
          <span className="font-medium">
            +{delta(top).toFixed(1)}% {top.metric} on <Mono>{top.name}</Mono>
          </span>
          <span className="text-muted-foreground">
            {top.main}
            {top.unit} → {top.head}
            {top.unit} vs main · threshold {top.threshold}% · blocks merge of{" "}
            <Link
              to={`/intents/${top.intent}`}
              className="font-mono text-primary hover:underline"
            >
              {top.intent}
            </Link>
          </span>
          <SoonButton
            size="sm"
            className="ml-auto"
            feature="Benchmark regression waivers"
          >
            Request waiver
          </SoonButton>
        </div>
      )}

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Suites"
          icon={TimerIcon}
          tone="primary"
          value={BENCH_SUITES.length}
          hint={`${totalBenches} benchmarks · ${tools} tools`}
        />
        <Stat
          label="Regressions"
          icon={TrendingUpIcon}
          tone="destructive"
          value={regressions.length}
          hint={`${blocking.length} blocking merges`}
        />
        <Stat
          label="Improvements"
          icon={TrendingDownIcon}
          tone="success"
          value={improvements.length}
          hint="beyond threshold vs main"
        />
        <Stat
          label="Noise (σ, bench-1)"
          icon={CpuIcon}
          value="1.3%"
          hint="pinned cores, turbo off, 5 runs"
        />
      </div>

      <SectionTitle>Results vs main</SectionTitle>
      <Card className="py-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="pl-4">Benchmark</TableHead>
              <TableHead>Suite</TableHead>
              <TableHead className="text-right">main</TableHead>
              <TableHead className="text-right">head</TableHead>
              <TableHead>Trend (last 7 on main → head)</TableHead>
              <TableHead className="text-right">Δ</TableHead>
              <TableHead className="pr-4 text-right">Gate</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {BENCH_RESULTS.map((r) => {
              const d = delta(r)
              const bad = d > r.threshold
              return (
                <TableRow key={r.name}>
                  <TableCell className="pl-4">
                    <Mono className="text-xs">{r.name}</Mono>
                    <div className="text-[11px] text-muted-foreground">
                      {r.metric}
                      {r.intent && (
                        <>
                          {" · "}
                          <Link
                            to={`/intents/${r.intent}`}
                            className="font-mono hover:text-primary"
                          >
                            {r.intent}
                          </Link>
                        </>
                      )}
                    </div>
                  </TableCell>
                  <TableCell className="text-xs text-muted-foreground">
                    {r.suite}
                  </TableCell>
                  <TableCell className="text-right font-mono text-xs text-muted-foreground tabular-nums">
                    {r.main}
                    {r.unit}
                  </TableCell>
                  <TableCell className="text-right font-mono text-xs tabular-nums">
                    {r.head}
                    {r.unit}
                  </TableCell>
                  <TableCell>
                    <TrendSpark r={r} />
                  </TableCell>
                  <TableCell className="text-right">
                    <DeltaPill r={r} />
                  </TableCell>
                  <TableCell className="pr-4 text-right text-xs">
                    {bad && r.blocks ? (
                      <span className="font-medium text-destructive">
                        blocks merge
                      </span>
                    ) : bad ? (
                      <span className="text-warning">warn</span>
                    ) : (
                      <span className="text-muted-foreground">
                        ±{r.threshold}% ok
                      </span>
                    )}
                  </TableCell>
                </TableRow>
              )
            })}
          </TableBody>
        </Table>
      </Card>

      <div className="grid gap-6 lg:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <GitCompareIcon className="size-4 text-primary" /> Variants ·{" "}
              {BENCH_VARIANTS.intent}
            </CardTitle>
            <CardDescription>
              <Mono>{BENCH_VARIANTS.bench}</Mono>, same node, same inputs. Lower
              is better.
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-3">
            {BENCH_VARIANTS.rows.map((v) => {
              const best =
                v.value === Math.min(...BENCH_VARIANTS.rows.map((x) => x.value))
              return (
                <div key={v.variant} className="flex flex-col gap-1">
                  <div className="flex items-center gap-2 text-sm">
                    <span
                      className={cn(
                        "flex size-5 items-center justify-center rounded font-mono text-[11px] font-semibold",
                        best
                          ? "bg-success/15 text-success"
                          : "bg-muted text-muted-foreground"
                      )}
                    >
                      {v.variant}
                    </span>
                    <Avatar
                      name={v.author}
                      agent
                      className="size-5 text-[9px]"
                    />
                    <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
                      {v.note}
                    </span>
                    <span className="font-mono text-xs tabular-nums">
                      {v.value}µs
                    </span>
                  </div>
                  <div className="relative h-2 overflow-hidden rounded-full bg-muted">
                    <div
                      className={cn(
                        "h-full rounded-full",
                        best
                          ? "bg-success"
                          : v.value > BENCH_VARIANTS.baseline
                            ? "bg-destructive/70"
                            : "bg-primary/70"
                      )}
                      style={{ width: `${(v.value / maxVariant) * 100}%` }}
                    />
                    <div
                      className="absolute inset-y-0 w-px bg-foreground/60"
                      style={{
                        left: `${(BENCH_VARIANTS.baseline / maxVariant) * 100}%`,
                      }}
                      title="main"
                    />
                  </div>
                  <div className="text-[11px] text-muted-foreground">
                    allocs {v.alloc}
                  </div>
                </div>
              )
            })}
            <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
              <span className="h-3 w-px bg-foreground/60" /> main{" "}
              {BENCH_VARIANTS.baseline}µs
            </div>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <BotIcon className="size-4 text-primary" /> Agent-proposed fixes
            </CardTitle>
            <CardDescription>
              bench-bot profiles regressions on the same node and opens a fix
              with evidence.
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-2">
            {PERF_FIXES.map((f) => (
              <div key={f.id} className="rounded-lg border p-3">
                <div className="flex items-center gap-2">
                  <Avatar name={f.agent} agent className="size-5 text-[9px]" />
                  <span className="text-sm font-medium">{f.target}</span>
                  <Mono className="ml-auto text-xs text-muted-foreground">
                    {f.id}
                  </Mono>
                </div>
                <div className="mt-1.5 text-xs text-muted-foreground">
                  {f.cause}
                </div>
                <div className="mt-1 text-xs">
                  <span className="text-success">Fix:</span> {f.fix}
                </div>
                <div className="mt-2 flex items-center justify-between gap-2">
                  <span className="text-[11px] text-muted-foreground">
                    {f.evidence}
                  </span>
                  <SoonButton size="sm" feature="Applying agent perf fixes">
                    Apply to {f.intent}
                  </SoonButton>
                </div>
              </div>
            ))}
          </CardContent>
        </Card>
      </div>

      <div className="grid gap-6 lg:grid-cols-[1fr_360px]">
        <div className="flex flex-col gap-3">
          <SectionTitle>Suites</SectionTitle>
          <div className="grid gap-3 md:grid-cols-2">
            {BENCH_SUITES.map((s) => (
              <Card key={s.name} size="sm">
                <CardContent className="flex flex-col gap-2">
                  <div className="flex items-center gap-2">
                    {s.status === "pass" && (
                      <CheckCircle2Icon className="size-4 text-success" />
                    )}
                    {s.status === "regression" && (
                      <OctagonAlertIcon className="size-4 text-destructive" />
                    )}
                    {s.status === "running" && (
                      <Loader2Icon className="size-4 animate-spin text-info" />
                    )}
                    <span className="font-medium">{s.name}</span>
                    <Pill className="ml-auto">{s.tool}</Pill>
                  </div>
                  <Mono className="truncate text-xs text-muted-foreground">
                    {s.command}
                  </Mono>
                  <div className="flex items-center justify-between text-[11px] text-muted-foreground">
                    <span className="flex items-center gap-1">
                      <PinIcon className="size-3" /> {s.pinnedTo}
                    </span>
                    <span>
                      {s.benches} benches · {s.lastRun}
                    </span>
                  </div>
                </CardContent>
              </Card>
            ))}
          </div>
        </div>
        <div className="flex flex-col gap-3">
          <SectionTitle>Pinned hardware</SectionTitle>
          <Card>
            <CardContent className="flex flex-col gap-2">
              {BENCH_HARDWARE.map((h) => (
                <div key={h.node} className="rounded-lg border bg-muted/30 p-3">
                  <div className="flex items-center gap-2">
                    <PinIcon className="size-3.5 text-primary" />
                    <Mono className="font-medium">{h.node}</Mono>
                    <span className="ml-auto text-[11px] text-muted-foreground">
                      {h.use}
                    </span>
                  </div>
                  <div className="mt-1 text-xs text-muted-foreground">
                    {h.detail}
                  </div>
                </div>
              ))}
              <p className="text-xs text-muted-foreground">
                Results are only compared within the same node class, so a
                laptop on battery never shows up as a regression.
              </p>
              <SoonButton size="sm" feature="Bench node classes" stage={1}>
                Configure node classes
              </SoonButton>
            </CardContent>
          </Card>
        </div>
      </div>
    </Page>
  )
}
