import { Link } from "react-router"
import {
  CameraIcon,
  FlaskConicalIcon,
  OctagonAlertIcon,
  PlayIcon,
} from "lucide-react"

import { Pill } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader, SectionTitle } from "@/components/app/page"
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
import { EVAL_MODELS, EVAL_REGRESSION, EVAL_SUITES } from "@/mock/review"

function Spark({ values, bad }: { values: number[]; bad?: boolean }) {
  const w = 96
  const h = 24
  const min = Math.min(...values) - 0.02
  const max = Math.max(...values) + 0.02
  const pts = values.map(
    (v, i) =>
      [
        (i / (values.length - 1)) * w,
        (1 - (v - min) / (max - min)) * h,
      ] as const
  )
  const d = pts
    .map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`)
    .join(" ")
  const [lx, ly] = pts[pts.length - 1]
  const color = bad ? "var(--destructive)" : "var(--foreground)"
  return (
    <svg
      viewBox={`0 0 ${w} ${h}`}
      className="h-6 w-24 overflow-visible"
      aria-hidden
    >
      <path
        d={d}
        fill="none"
        stroke={color}
        strokeOpacity={bad ? 1 : 0.6}
        strokeWidth={1.5}
        strokeLinejoin="round"
      />
      <circle cx={lx} cy={ly} r={2.5} fill={color} />
    </svg>
  )
}

const pct = (v: number) => `${Math.round(v * 100)}`

export function AgentEvalsPage() {
  const r = EVAL_REGRESSION
  const best = Math.max(...EVAL_MODELS.map((m) => m.score))
  return (
    <Page>
      <PageHeader title="Agent evals" badge={<PreviewBadge />} />
      <PreviewBanner>
        Prompts, skills and agents tested like code: a score for each suite and
        model, and a drop stops the rollout.
      </PreviewBanner>
      <div className="flex flex-wrap items-center gap-3 rounded-xl border border-destructive/30 bg-destructive/[0.06] px-4 py-3 text-sm">
        <OctagonAlertIcon className="size-4 shrink-0 text-destructive" />
        <span className="font-medium">
          <Mono>{r.suite}</Mono> dropped {pct(r.from)} → {pct(r.to)}
        </span>
        <span className="min-w-0 text-muted-foreground">
          {r.change} · blocks rollout of{" "}
          <Link
            to={`/intents/${r.intent}`}
            className="font-mono text-foreground hover:underline"
          >
            {r.intent}
          </Link>{" "}
          · failing: {r.failing.join(", ")}
        </span>
        <SoonButton
          size="sm"
          className="ml-auto"
          feature="Eval regression details"
        >
          View failing cases
        </SoonButton>
      </div>

      <div className="flex flex-col gap-3">
        <SectionTitle
          right={
            <div className="flex gap-2">
              <SoonButton
                size="sm"
                feature="Capturing eval cases from sessions"
              >
                <CameraIcon /> Capture case from session
              </SoonButton>
              <SoonButton
                size="sm"
                variant="default"
                feature="Running eval suites"
                stage={1}
              >
                <PlayIcon /> Run affected evals
              </SoonButton>
            </div>
          }
        >
          Eval suites · <Mono>.gittem/evals/</Mono>
        </SectionTitle>
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="pl-4">Suite</TableHead>
                <TableHead>Grading</TableHead>
                <TableHead className="text-right">Cases</TableHead>
                <TableHead>Last 7 runs</TableHead>
                <TableHead className="text-right">Score</TableHead>
                <TableHead className="pr-4 text-right">Cost / run</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {EVAL_SUITES.map((s) => {
                const d = s.score - s.prev
                return (
                  <TableRow key={s.name}>
                    <TableCell className="pl-4">
                      <Mono className="text-[13px] font-medium">{s.name}</Mono>
                      <div className="text-[11px] text-muted-foreground">
                        {s.target}
                      </div>
                    </TableCell>
                    <TableCell className="text-xs text-muted-foreground">
                      {s.grading}
                    </TableCell>
                    <TableCell className="text-right font-mono text-xs tabular-nums">
                      {s.cases}
                    </TableCell>
                    <TableCell>
                      <Spark values={s.trend} bad={s.regression} />
                    </TableCell>
                    <TableCell className="text-right">
                      <span className="font-mono text-sm font-medium tabular-nums">
                        {pct(s.score)}
                      </span>
                      <span
                        className={cn(
                          "ml-1.5 font-mono text-[11px] tabular-nums",
                          d > 0.005
                            ? "text-success"
                            : d < -0.005
                              ? "text-destructive"
                              : "text-muted-foreground"
                        )}
                      >
                        {Math.abs(d) < 0.005
                          ? "±0"
                          : `${d > 0 ? "+" : "−"}${pct(Math.abs(d))}`}
                      </span>
                    </TableCell>
                    <TableCell className="pr-4 text-right font-mono text-xs text-muted-foreground tabular-nums">
                      {s.cost}
                    </TableCell>
                  </TableRow>
                )
              })}
            </TableBody>
          </Table>
        </Card>
      </div>

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <FlaskConicalIcon className="size-4 text-muted-foreground" /> Model
            comparison · <Mono>refund-implementer</Mono>
          </CardTitle>
          <CardDescription>
            Model upgrades are compared side by side on the same cases before
            they go live.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2.5">
          {EVAL_MODELS.map((m) => (
            <div
              key={m.model}
              className="grid items-center gap-3 text-sm md:grid-cols-[200px_1fr_140px]"
            >
              <div className="flex items-center gap-2">
                <span className="font-medium">{m.model}</span>
                <Pill>{m.version}</Pill>
              </div>
              <div className="flex items-center gap-2">
                <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                  <div
                    className={cn(
                      "h-full rounded-full",
                      m.score === best ? "bg-foreground" : "bg-foreground/40"
                    )}
                    style={{ width: `${m.score * 100}%` }}
                  />
                </div>
                <span className="w-8 text-right font-mono text-xs tabular-nums">
                  {pct(m.score)}
                </span>
              </div>
              <div className="text-right font-mono text-[11px] text-muted-foreground tabular-nums">
                {m.tokens} tok · {m.cost}
              </div>
            </div>
          ))}
        </CardContent>
      </Card>
    </Page>
  )
}
