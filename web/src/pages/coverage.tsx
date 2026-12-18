import { useEffect, useMemo, useRef, useState } from "react"
import { Link } from "react-router"
import {
  AlertTriangleIcon,
  Loader2Icon,
  PlayIcon,
  ShieldCheckIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type { CoveragePatch, CoveragePoint, CoverageView } from "@/api/types"
import { useApi } from "@/api/use-api"
import {
  DocsLink,
  EmptyState,
  Mono,
  Page,
  PageHeader,
  Stat,
} from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { duration, num, timeAgo } from "@/lib/format"
import { cn } from "@/lib/utils"
import { fileHref } from "./code/shared"
import { errorText, showError } from "@/lib/errors"

const pct = (covered: number, lines: number) =>
  lines ? (100 * covered) / lines : 0
const fmtPct = (p: number) => `${p.toFixed(1)}%`
const short = (c: string) => c.slice(0, 9)

export function CoveragePage() {
  const projectId = useHub(currentProjectId)
  const version = useHub((s) => s.coverageVersion)
  const res = useApi(() => api.coverage(projectId), [projectId, version])
  const [starting, setStarting] = useState(false)
  const v = res.data
  const running = starting || !!v?.running

  const run = async () => {
    setStarting(true)
    try {
      await api.runCoverage(projectId)
      res.reload()
    } catch (e) {
      showError("Couldn't start the coverage run", e)
    } finally {
      setStarting(false)
    }
  }

  return (
    <Page>
      <PageHeader
        icon={ShieldCheckIcon}
        title="Coverage"
        actions={
          <>
            <DocsLink path="reference/cli.md#gm-coverage">Docs</DocsLink>
            <Button size="sm" onClick={run} disabled={running || !v}>
              {running ? (
                <Loader2Icon className="size-4 animate-spin" />
              ) : (
                <PlayIcon className="size-4" />
              )}
              {running ? "Running the suite…" : "Run the full suite"}
            </Button>
          </>
        }
      />
      {!v ? (
        res.error ? (
          <EmptyState icon={ShieldCheckIcon} title="Couldn't load coverage">
            {res.error}
          </EmptyState>
        ) : (
          <div className="flex items-center gap-2 text-sm text-muted-foreground">
            <Loader2Icon className="size-4 animate-spin" /> Loading coverage…
          </div>
        )
      ) : (
        <CoverageBody v={v} running={running} />
      )}
    </Page>
  )
}

function CoverageBody({ v, running }: { v: CoverageView; running: boolean }) {
  const full = v.points.filter((p) => p.scope === "full")
  const last = full[full.length - 1]
  const prev = full[full.length - 2]
  const latest = v.latest
  const problems = (latest?.runs ?? []).filter(
    (r) => r.status === "failed" || r.status === "missing"
  )

  return (
    <div className="flex flex-col gap-6">
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Coverage"
          tone="primary"
          value={last ? fmtPct(last.pct) : "—"}
          hint={
            last && prev
              ? `${last.pct - prev.pct >= 0 ? "+" : ""}${(last.pct - prev.pct).toFixed(1)} since ${short(prev.commit)}`
              : last
                ? `at ${short(last.commit)}`
                : "no full run yet"
          }
        />
        <Stat
          label="Lines run by tests"
          value={last ? num(last.covered) : "—"}
          hint={
            last
              ? `of ${num(last.lines)} in ${num(last.files)} files`
              : undefined
          }
        />
        <Stat
          label="Last run"
          value={latest ? timeAgo(latest.at) : "—"}
          hint={
            latest
              ? `${latest.scope === "full" ? "full suite" : "affected tests"} · ${duration(latest.ms)}`
              : undefined
          }
        />
        <Stat
          label="Tracking"
          value={v.tracking ? "Every commit" : "On demand"}
          hint={
            v.tracking
              ? "a full run each time main moves"
              : "coverage: track in project.yaml"
          }
        />
      </div>

      {running && (
        <div className="flex items-center gap-2 rounded-lg border bg-card px-4 py-3 text-sm">
          <Loader2Icon className="size-4 animate-spin" />
          Running the whole suite under coverage. This page updates when it
          finishes.
        </div>
      )}

      {problems.length > 0 && (
        <div className="flex flex-col gap-2 rounded-lg border border-warning/40 bg-warning/5 px-4 py-3 text-sm">
          {problems.map((r) => (
            <div key={r.tool + r.unit} className="flex gap-2">
              <AlertTriangleIcon className="mt-0.5 size-4 shrink-0 text-warning" />
              <div className="min-w-0">
                <span className="font-medium">
                  {r.tool}
                  {r.unit ? ` in ${r.unit}` : ""}
                </span>{" "}
                {r.status === "missing"
                  ? "isn't installed"
                  : "didn't produce a report"}
                {r.detail && (
                  <pre className="mt-1 max-h-32 overflow-auto font-mono text-xs whitespace-pre-wrap text-muted-foreground">
                    {r.detail}
                  </pre>
                )}
              </div>
            </div>
          ))}
        </div>
      )}

      {v.points.length === 0 ? (
        <EmptyState icon={ShieldCheckIcon} title="No coverage yet">
          {v.tools.length === 0
            ? "No coverage tool for this project's languages."
            : `Run the full suite to measure it with ${v.tools
                .map((t) => t.tool + (t.installed ? "" : " (not installed)"))
                .join(", ")}.`}
        </EmptyState>
      ) : (
        <>
          {full.length > 0 && (
            <section className="flex flex-col gap-2">
              <h2 className="text-sm font-medium">Over time</h2>
              <TrendChart points={full} />
            </section>
          )}
          <Changes />
          {latest && <Files latest={latest} />}
          <Runs points={v.points} />
        </>
      )}
    </div>
  )
}

/** Coverage of the full runs over time: one series, hover for each run. */
function TrendChart({ points }: { points: CoveragePoint[] }) {
  const [hover, setHover] = useState<number | null>(null)
  // Draw at the card's own width, so the chart fills it without stretching text or marks.
  const box = useRef<HTMLDivElement>(null)
  const [w, setW] = useState(800)
  useEffect(() => {
    const el = box.current
    if (!el) return
    const ro = new ResizeObserver(([e]) =>
      setW(Math.max(240, Math.round(e.contentRect.width)))
    )
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  const h = 176
  const pad = { l: 40, r: 12, t: 12, b: 24 }
  const lo = Math.max(
    0,
    Math.floor(Math.min(...points.map((p) => p.pct)) / 10) * 10 - 10
  )
  const hi = Math.min(
    100,
    Math.ceil(Math.max(...points.map((p) => p.pct)) / 10) * 10 + 10
  )
  const x = (i: number) =>
    points.length === 1
      ? (pad.l + w - pad.r) / 2
      : pad.l + (i / (points.length - 1)) * (w - pad.l - pad.r)
  const y = (v: number) =>
    pad.t + (1 - (v - lo) / (hi - lo)) * (h - pad.t - pad.b)
  const d = points
    .map((p, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(p.pct).toFixed(1)}`)
    .join(" ")
  const ticks = [lo, (lo + hi) / 2, hi]
  const hp = hover === null ? null : points[hover]

  return (
    <div ref={box} className="relative rounded-xl border bg-card">
      <svg
        viewBox={`0 0 ${w} ${h}`}
        width={w}
        height={h}
        className="block"
        role="img"
        aria-label={`Coverage over ${points.length} runs, from ${fmtPct(points[0].pct)} to ${fmtPct(points[points.length - 1].pct)}`}
        onMouseLeave={() => setHover(null)}
        onMouseMove={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          const px = ((e.clientX - r.left) / r.width) * w
          let best = 0
          points.forEach((_, i) => {
            if (Math.abs(x(i) - px) < Math.abs(x(best) - px)) best = i
          })
          setHover(best)
        }}
      >
        {ticks.map((t) => (
          <g key={t}>
            <line
              x1={pad.l}
              x2={w - pad.r}
              y1={y(t)}
              y2={y(t)}
              stroke="var(--border)"
              strokeWidth={1}
            />
            <text
              x={pad.l - 6}
              y={y(t) + 4}
              textAnchor="end"
              className="fill-muted-foreground text-[11px]"
            >
              {t.toFixed(0)}%
            </text>
          </g>
        ))}
        <text x={pad.l} y={h - 6} className="fill-muted-foreground text-[11px]">
          {new Date(points[0].at).toLocaleDateString()}
        </text>
        <text
          x={w - pad.r}
          y={h - 6}
          textAnchor="end"
          className="fill-muted-foreground text-[11px]"
        >
          {new Date(points[points.length - 1].at).toLocaleDateString()}
        </text>
        {hp && hover !== null && (
          <line
            x1={x(hover)}
            x2={x(hover)}
            y1={pad.t}
            y2={h - pad.b}
            stroke="var(--muted-foreground)"
            strokeDasharray="3 3"
            strokeWidth={1}
          />
        )}
        <path
          d={d}
          fill="none"
          stroke="var(--primary)"
          strokeWidth={2}
          strokeLinejoin="round"
          strokeLinecap="round"
        />
        {points.map((p, i) => (
          <circle
            key={p.at}
            cx={x(i)}
            cy={y(p.pct)}
            r={hover === i ? 5 : 3.5}
            fill="var(--primary)"
            stroke="var(--card)"
            strokeWidth={2}
          />
        ))}
      </svg>
      {hp && hover !== null && (
        <div
          className="pointer-events-none absolute top-2 rounded-md border bg-popover px-2.5 py-1.5 text-xs shadow-md"
          style={{
            left: `${(x(hover) / w) * 100}%`,
            transform: `translateX(${hover > points.length / 2 ? "-105%" : "5%"})`,
          }}
        >
          <div className="font-medium tabular-nums">{fmtPct(hp.pct)}</div>
          <div className="text-muted-foreground">
            {num(hp.covered)} of {num(hp.lines)} lines
          </div>
          <div className="text-muted-foreground">
            <Mono>{short(hp.commit)}</Mono> · {new Date(hp.at).toLocaleString()}
          </div>
        </div>
      )}
    </div>
  )
}

/** Each checkout with changes: which of its changed lines no test runs. */
function Changes() {
  const projectId = useHub(currentProjectId)
  const wts = useApi(() => api.worktrees(), [projectId])
  const changed = (wts.data?.worktrees ?? []).filter(
    (w) => w.changed + w.untracked > 0 || w.ahead > 0
  )
  if (changed.length === 0) return null
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-sm font-medium">Changes in progress</h2>
      <div className="flex flex-col divide-y rounded-xl border bg-card">
        {changed.map((w) => (
          <ChangeRow
            key={w.path}
            path={w.path}
            label={w.branch ?? short(w.head)}
            agent={w.agent}
          />
        ))}
      </div>
    </section>
  )
}

function ChangeRow({
  path,
  label,
  agent,
}: {
  path: string
  label: string
  agent: string | null
}) {
  const [state, setState] = useState<CoveragePatch | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const check = async () => {
    setBusy(true)
    setError(null)
    try {
      let s = await api.coveragePatch(path, 50)
      while (s.running) s = await api.coveragePatch(path, 50)
      setState(s)
    } catch (e) {
      setError(errorText(e))
    } finally {
      setBusy(false)
    }
  }
  const p = state?.patch
  const failed = state?.runs.filter((r) => r.status === "failed") ?? []
  return (
    <div className="flex flex-col gap-2 px-4 py-3">
      <div className="flex items-center gap-3">
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-medium">{label}</div>
          <div className="truncate text-xs text-muted-foreground">
            {agent ? `${agent} · ` : ""}
            <Mono>{path}</Mono>
          </div>
        </div>
        {p && state && state.tests > 0 && p.lines > 0 && (
          <Badge variant={p.covered === p.lines ? "secondary" : "outline"}>
            {p.covered} of {p.lines} changed lines tested
          </Badge>
        )}
        <Button size="sm" variant="outline" onClick={check} disabled={busy}>
          {busy && <Loader2Icon className="size-4 animate-spin" />}
          {busy ? "Running affected tests…" : state ? "Check again" : "Check"}
        </Button>
      </div>
      {error && <div className="text-xs text-destructive">{error}</div>}
      {state?.error && (
        <div className="text-xs text-destructive">{state.error}</div>
      )}
      {state && state.tests === 0 && (
        <div className="text-xs text-muted-foreground">
          No tests are affected by this change.
        </div>
      )}
      {failed.map((r) => (
        <div key={r.tool + r.unit} className="text-xs text-warning">
          {r.tool} didn't produce a report
          {r.detail ? `: ${r.detail.split("\n").pop()}` : ""}
        </div>
      ))}
      {p && (p.uncovered.length > 0 || p.not_measured.length > 0) && (
        <ul className="flex flex-col gap-0.5 text-xs">
          {p.uncovered.map(([f, rs]) => (
            <li key={f}>
              <span className="text-muted-foreground">not run: </span>
              <Link
                className="font-mono hover:underline"
                to={fileHref(f, rs[0][0])}
              >
                {f}
              </Link>
              <span className="font-mono text-muted-foreground">
                :{rs.map(([a, b]) => (a === b ? a : `${a}-${b}`)).join(",")}
              </span>
            </li>
          ))}
          {p.not_measured.map((f) => (
            <li key={f}>
              <span className="text-muted-foreground">no test loads </span>
              <Link className="font-mono hover:underline" to={fileHref(f)}>
                {f}
              </Link>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

const FILES_PAGE = 100

function Files({ latest }: { latest: NonNullable<CoverageView["latest"]> }) {
  const [q, setQ] = useState("")
  const [n, setN] = useState(FILES_PAGE)
  const files = useMemo(() => {
    const l = q.toLowerCase()
    return l
      ? latest.files.filter((f) => f.path.toLowerCase().includes(l))
      : latest.files
  }, [latest, q])
  return (
    <section className="flex flex-col gap-2">
      <div className="flex items-center gap-3">
        <h2 className="text-sm font-medium">
          Files, most untested lines first
        </h2>
        <span className="text-xs text-muted-foreground">
          {latest.scope === "full" ? "full run" : "affected tests"} at{" "}
          <Mono>{short(latest.commit)}</Mono>
        </span>
        <Input
          value={q}
          onChange={(e) => setQ(e.target.value)}
          placeholder="Filter files"
          className="ml-auto h-8 w-56"
        />
      </div>
      <div className="rounded-xl border bg-card">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>File</TableHead>
              <TableHead className="w-40">Coverage</TableHead>
              <TableHead className="w-28 text-right">Not run</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {files.slice(0, n).map((f) => {
              const p = pct(f.covered, f.lines)
              return (
                <TableRow key={f.path}>
                  <TableCell className="max-w-0 truncate">
                    <Link
                      className="font-mono text-xs hover:underline"
                      to={fileHref(f.path)}
                    >
                      {f.path}
                    </Link>
                  </TableCell>
                  <TableCell>
                    <div className="flex items-center gap-2">
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                        <div
                          className="h-full rounded-full bg-primary"
                          style={{ width: `${p}%` }}
                        />
                      </div>
                      <span className="w-12 text-right text-xs tabular-nums">
                        {p.toFixed(0)}%
                      </span>
                    </div>
                  </TableCell>
                  <TableCell className="text-right text-xs tabular-nums">
                    {num(f.lines - f.covered)} of {num(f.lines)}
                  </TableCell>
                </TableRow>
              )
            })}
          </TableBody>
        </Table>
        {files.length > n && (
          <div className="border-t p-2 text-center">
            <Button
              variant="ghost"
              size="sm"
              onClick={() => setN(n + FILES_PAGE)}
            >
              Show {num(Math.min(FILES_PAGE, files.length - n))} more of{" "}
              {num(files.length - n)}
            </Button>
          </div>
        )}
      </div>
    </section>
  )
}

function Runs({ points }: { points: CoveragePoint[] }) {
  const rows = [...points].reverse()
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-sm font-medium">Runs</h2>
      <div className="rounded-xl border bg-card">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>When</TableHead>
              <TableHead>Commit</TableHead>
              <TableHead>Tests</TableHead>
              <TableHead className="text-right">Coverage</TableHead>
              <TableHead className="text-right">Lines</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((p) => (
              <TableRow key={p.at + p.commit}>
                <TableCell className="text-xs text-muted-foreground">
                  {new Date(p.at).toLocaleString()}
                </TableCell>
                <TableCell className="text-xs">
                  <Mono>{short(p.commit)}</Mono>
                  {p.branch && (
                    <span className="ml-2 text-muted-foreground">
                      {p.branch}
                    </span>
                  )}
                  {p.dirty && (
                    <span className="ml-2 text-muted-foreground">
                      + uncommitted
                    </span>
                  )}
                </TableCell>
                <TableCell className="text-xs">
                  {p.scope === "full" ? "full suite" : "affected"}
                </TableCell>
                <TableCell
                  className={cn(
                    "text-right text-xs tabular-nums",
                    p.scope !== "full" && "text-muted-foreground"
                  )}
                >
                  {fmtPct(p.pct)}
                </TableCell>
                <TableCell className="text-right text-xs tabular-nums">
                  {num(p.covered)} / {num(p.lines)}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
    </section>
  )
}
