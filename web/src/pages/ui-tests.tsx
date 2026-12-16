import { useState } from "react"
import { Link } from "react-router"
import {
  BotIcon,
  CircleCheckIcon,
  CircleDotIcon,
  MonitorPlayIcon,
  OctagonAlertIcon,
  PlayIcon,
  SparklesIcon,
  TrendingDownIcon,
} from "lucide-react"

import { CodeView } from "@/components/app/code-view"
import { CheckIcon, Pill } from "@/components/app/mock-ui"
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
  soon,
  SoonButton,
} from "@/components/app/preview"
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
  MERGES,
  TEST_CODE,
  TRACE,
  UI_TESTS,
  VERIFIED,
  type Merge,
  type PerfMetric,
  type TestStatus,
} from "@/mock/ui-tests"

function deltaTone(m: PerfMetric) {
  const d = m.after - m.before
  const pct = (d / m.before) * 100
  if (m.after > m.budget) return "destructive"
  if (pct > 5) return "warning"
  if (pct < -5) return "success"
  return "muted"
}

const TONE_TEXT = {
  destructive: "text-destructive",
  warning: "text-warning",
  success: "text-success",
  muted: "text-muted-foreground",
} as const
const TONE_VAR = {
  destructive: "var(--destructive)",
  warning: "var(--warning)",
  success: "var(--success)",
  muted: "var(--muted-foreground)",
} as const

function Trend({ m }: { m: PerfMetric }) {
  const w = 110
  const h = 24
  const v = m.trend
  const max = Math.max(...v, m.budget * 0.5)
  const min = Math.min(...v) * 0.9
  const span = max - min || 1
  const y = (x: number) => 2 + (1 - (x - min) / span) * (h - 4)
  const d = v
    .map(
      (x, i) =>
        `${i ? "L" : "M"}${((i / (v.length - 1)) * w).toFixed(1)},${y(x).toFixed(1)}`
    )
    .join(" ")
  const tone = deltaTone(m)
  const budgetY = y(m.budget)
  return (
    <svg
      viewBox={`0 0 ${w} ${h}`}
      className="h-6 w-[110px] overflow-visible"
      aria-hidden
    >
      {budgetY >= 0 && budgetY <= h && (
        <line
          x1={0}
          x2={w}
          y1={budgetY}
          y2={budgetY}
          stroke="var(--destructive)"
          strokeOpacity={0.35}
          strokeDasharray="2 2"
        />
      )}
      <path
        d={d}
        fill="none"
        stroke="var(--primary)"
        strokeOpacity={0.6}
        strokeWidth={1.25}
        strokeLinejoin="round"
      />
      <circle cx={w} cy={y(v[v.length - 1])} r={2.5} fill={TONE_VAR[tone]} />
    </svg>
  )
}

function MergeRow({
  m,
  open,
  onToggle,
}: {
  m: Merge
  open: boolean
  onToggle: () => void
}) {
  return (
    <div className="border-b last:border-0">
      <button
        type="button"
        onClick={onToggle}
        className="flex w-full flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2.5 text-left hover:bg-muted/40"
      >
        {m.verdict === "regression" ? (
          <OctagonAlertIcon className="size-4 text-destructive" />
        ) : m.verdict === "improved" ? (
          <TrendingDownIcon className="size-4 text-success" />
        ) : (
          <CircleCheckIcon className="size-4 text-success" />
        )}
        <Mono className="text-xs text-muted-foreground">{m.sha}</Mono>
        <Link
          to={`/intents/${m.intent}`}
          onClick={(e) => e.stopPropagation()}
          className="font-mono text-xs hover:underline"
        >
          {m.intent}
        </Link>
        <span className="min-w-0 flex-1 truncate text-sm font-medium">
          {m.title}
        </span>
        <span
          className={cn(
            "text-xs",
            m.verdict === "regression"
              ? "text-destructive"
              : "text-muted-foreground"
          )}
        >
          {m.summary}
        </span>
        <span className="w-24 text-right text-[11px] text-muted-foreground">
          {m.at}
        </span>
      </button>
      {open && (
        <div className="mx-4 mb-3 overflow-hidden rounded-lg border">
          <div className="grid grid-cols-[minmax(0,1.6fr)_minmax(0,1.2fr)_70px_110px_60px] items-center gap-3 border-b bg-muted/40 px-3 py-1.5 text-[11px] text-muted-foreground">
            <span>Interaction</span>
            <span>before → after</span>
            <span className="text-right">delta</span>
            <span>last 20 merges</span>
            <span className="text-right">budget</span>
          </div>
          {m.metrics.map((x) => {
            const tone = deltaTone(x)
            const d = x.after - x.before
            return (
              <div
                key={x.name}
                className="grid grid-cols-[minmax(0,1.6fr)_minmax(0,1.2fr)_70px_110px_60px] items-center gap-3 border-b px-3 py-1.5 text-xs last:border-0"
              >
                <span className="truncate">{x.name}</span>
                <span className="font-mono tabular-nums">
                  <span className="text-muted-foreground">{x.before}</span> →{" "}
                  <span
                    className={cn(tone === "destructive" && "text-destructive")}
                  >
                    {x.after}
                  </span>{" "}
                  <span className="text-muted-foreground">{x.unit}</span>
                </span>
                <span
                  className={cn(
                    "text-right font-mono tabular-nums",
                    TONE_TEXT[tone]
                  )}
                >
                  {d > 0 ? "+" : d < 0 ? "−" : "±"}
                  {Math.abs(d)}
                </span>
                <Trend m={x} />
                <span className="text-right font-mono text-[11px] text-muted-foreground tabular-nums">
                  {x.budget}
                  {x.unit === "KB" ? "KB" : ""}
                </span>
              </div>
            )
          })}
          {m.verdict === "regression" && (
            <div className="flex flex-wrap items-center gap-2 border-t bg-destructive/[0.05] px-3 py-2 text-xs">
              <span className="min-w-0 flex-1">
                Merge blocked. Trace points at <Mono>GraphView</Mono> building
                the edge index on every hover; the agent can fix it or you can
                waive with a reason.
              </span>
              <SoonButton size="xs" feature="Agent perf fixes">
                <BotIcon /> Ask agent to fix
              </SoonButton>
              <SoonButton
                size="xs"
                variant="ghost"
                feature="Waiving perf budgets"
              >
                Waive
              </SoonButton>
            </div>
          )}
        </div>
      )}
    </div>
  )
}

const STATUS_META: Record<TestStatus, { label: string; cls: string }> = {
  pass: { label: "passed", cls: "text-success" },
  fail: { label: "failed", cls: "text-destructive" },
  flaky: { label: "flaky", cls: "text-warning" },
  running: { label: "running", cls: "text-foreground" },
}

/** Tiny wireframe of the page at each trace step. */
function StepShot({
  shot,
  active,
}: {
  shot: (typeof TRACE)[number]["shot"]
  active: boolean
}) {
  const checked = shot === "check1" ? 1 : shot === "page" ? 0 : 2
  const done = shot === "done"
  return (
    <div
      className={cn(
        "flex aspect-[16/10] w-full flex-col gap-[6%] overflow-hidden rounded border bg-white p-[6%] dark:bg-[oklch(0.2_0_0)]",
        active && "ring-1 ring-foreground/40"
      )}
    >
      <span className="h-[10%] w-[45%] rounded-sm bg-black/8 dark:bg-white/12" />
      {[0, 1, 2].map((i) => (
        <div key={i} className="flex h-[11%] items-center gap-[5%]">
          <span
            className={cn(
              "aspect-square h-full rounded-[2px] border border-black/30 dark:border-white/30",
              i < checked && "bg-black/60 dark:bg-white/50"
            )}
          />
          <span className="h-[70%] w-[50%] rounded-sm bg-black/[0.05] dark:bg-white/6" />
          {done && i < 2 && (
            <span className="ml-auto h-[70%] w-[18%] rounded-full bg-success/40" />
          )}
        </div>
      ))}
      <div className="mt-auto flex h-[14%] items-center gap-[5%]">
        <span
          className={cn(
            "h-full w-[30%] rounded-sm",
            shot === "total" ? "bg-warning/40" : "bg-black/8 dark:bg-white/12"
          )}
        />
        <span
          className={cn(
            "ml-auto h-full w-[36%] rounded-sm",
            shot === "submit" ? "bg-warning/60" : "bg-black/60 dark:bg-white/40"
          )}
        />
      </div>
    </div>
  )
}

function GeneratedTests() {
  const [sel, setSel] = useState("t2")
  const [step, setStep] = useState(TRACE.length - 1)
  return (
    <div className="grid gap-6 xl:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
      <div className="flex min-w-0 flex-col gap-3">
        <Card className="gap-0 py-0">
          <div className="flex items-center justify-between border-b px-4 py-2.5">
            <span className="text-sm font-medium">
              Tests for{" "}
              <Link to="/intents/INT-142" className="font-mono hover:underline">
                INT-142
              </Link>
            </span>
            <span className="text-[11px] text-muted-foreground">
              written by test-writer · run on mac-mini, cloud-1
            </span>
          </div>
          {UI_TESTS.map((x) => (
            <button
              key={x.id}
              type="button"
              onClick={() => setSel(x.id)}
              className={cn(
                "flex w-full flex-col gap-0.5 border-b px-4 py-2 text-left transition-colors last:border-0 hover:bg-muted/40",
                x.id === sel && "bg-muted/60"
              )}
            >
              <div className="flex items-center gap-2 text-sm">
                <span
                  className={cn(
                    "w-12 shrink-0 text-[11px] font-medium",
                    STATUS_META[x.status].cls
                  )}
                >
                  {STATUS_META[x.status].label}
                </span>
                <span className="min-w-0 flex-1 truncate font-medium">
                  {x.name}
                </span>
                <span
                  className={cn(
                    "font-mono text-[11px] tabular-nums",
                    x.status === "flaky"
                      ? "text-warning"
                      : "text-muted-foreground"
                  )}
                >
                  {x.runs}
                </span>
                <span className="w-12 text-right font-mono text-[11px] text-muted-foreground tabular-nums">
                  {(x.ms / 1000).toFixed(1)}s
                </span>
              </div>
              <div className="truncate pl-14 text-[11px] text-muted-foreground">
                {x.criterion}
              </div>
            </button>
          ))}
        </Card>
        {UI_TESTS.find((x) => x.id === sel)?.status === "flaky" && (
          <div className="flex items-start gap-3 rounded-xl border border-dashed px-4 py-3 text-xs">
            <SparklesIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
            <div>
              <span className="font-medium">Flaky: passed 9/10 runs.</span> The
              failing run clicked Refund before the idempotency key was set
              (race on hydration). Quarantined from merge gates; test-writer
              proposed a fix waiting on <Mono>[data-ready]</Mono>.
            </div>
          </div>
        )}
        <Card className="gap-0 overflow-hidden py-0">
          <div className="border-b px-4 py-2 text-[11px] text-muted-foreground">
            <Mono>e2e/int-142/refund-line-items.spec.ts</Mono> · generated,
            reviewed like any code
          </div>
          <CodeView
            content={TEST_CODE}
            className="max-h-[320px] py-2 text-[11.5px]"
          />
        </Card>
      </div>

      <div className="flex min-w-0 flex-col gap-6">
        <Card>
          <CardHeader>
            <CardTitle>Trace · refund two line items</CardTitle>
            <CardDescription>
              Every action with a screenshot, DOM snapshot and network log.
              Click a step.
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-3">
            <div className="grid grid-cols-3 gap-2 sm:grid-cols-6">
              {TRACE.map((s, i) => (
                <button
                  key={s.action}
                  type="button"
                  onClick={() => setStep(i)}
                  className="flex flex-col gap-1 text-left"
                >
                  <StepShot shot={s.shot} active={i === step} />
                  <span
                    className={cn(
                      "font-mono text-[10px]",
                      i === step ? "text-foreground" : "text-muted-foreground"
                    )}
                  >
                    {i + 1} · {s.ms}ms
                  </span>
                </button>
              ))}
            </div>
            <div className="flex flex-col divide-y rounded-lg border">
              {TRACE.map((s, i) => (
                <button
                  key={s.action}
                  type="button"
                  onClick={() => setStep(i)}
                  className={cn(
                    "flex items-center gap-2.5 px-3 py-1.5 text-left text-xs hover:bg-muted/40",
                    i === step && "bg-muted/60"
                  )}
                >
                  <CheckIcon status="pass" className="size-3.5" />
                  <Mono className="min-w-0 flex-1 truncate">{s.action}</Mono>
                  <span className="font-mono text-[11px] text-muted-foreground tabular-nums">
                    {s.ms}ms
                  </span>
                </button>
              ))}
            </div>
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle>Verified behaviour on the intent</CardTitle>
            <CardDescription>
              Acceptance criteria mapped to the tests that prove them.
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-2">
            {VERIFIED.map((v) => (
              <div key={v.check} className="flex items-center gap-2.5 text-sm">
                <CheckIcon status={v.status} />
                <span className="min-w-0 flex-1 truncate font-medium">
                  {v.check}
                </span>
                <Mono className="text-[11px] text-muted-foreground">
                  {v.tests}
                </Mono>
              </div>
            ))}
          </CardContent>
        </Card>
      </div>
    </div>
  )
}

export function UiTestsPage() {
  const [open, setOpen] = useState<string | null>(MERGES[0].sha)
  return (
    <Page>
      <PageHeader
        icon={MonitorPlayIcon}
        title="UI tests & perf"
        badge={<PreviewBadge />}
        description="Every merge runs the interaction perf suite and the Playwright tests in gittem's own browsers on your nodes. Agents write the tests from an intent's acceptance criteria; regressions over budget block the merge."
        actions={
          <>
            <SoonButton feature="Recording browser flows">
              <CircleDotIcon /> Record a flow
            </SoonButton>
            <SoonButton feature="Running tests on all browsers">
              <PlayIcon /> Run on all browsers
            </SoonButton>
            <Button onClick={() => soon("Generating tests from intents")}>
              <BotIcon /> Generate tests from intent
            </Button>
          </>
        }
      />
      <PreviewBanner>
        Budgets live in <Mono>.gittem/perf.yaml</Mono> (100 ms per interaction
        by default). Browsers are Chromium, WebKit and Firefox on any node; runs
        are cached by the affected routes from the code graph.
      </PreviewBanner>

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Merges measured"
          value="212"
          hint="last 30 days · 6 interactions each"
        />
        <Stat
          label="Regressions blocked"
          icon={OctagonAlertIcon}
          tone="destructive"
          value={4}
          hint="1 open: c41e9a2"
        />
        <Stat
          label="Generated tests"
          value={186}
          hint="from 41 intents · 92% kept after review"
        />
        <Stat
          label="Flaky"
          tone="warning"
          value="1.6%"
          hint="quarantined automatically"
        />
      </div>

      <SectionTitle>Performance per merge</SectionTitle>
      <Card className="gap-0 py-0">
        {MERGES.map((m) => (
          <MergeRow
            key={m.sha}
            m={m}
            open={open === m.sha}
            onToggle={() => setOpen((o) => (o === m.sha ? null : m.sha))}
          />
        ))}
      </Card>

      <SectionTitle right={<Pill>agent-generated</Pill>}>
        Playwright tests
      </SectionTitle>
      <GeneratedTests />
    </Page>
  )
}
