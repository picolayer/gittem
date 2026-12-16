import { useEffect, useMemo, useState } from "react"
import { Link } from "react-router"
import { GaugeIcon, Loader2Icon } from "lucide-react"

import { api } from "@/api/client"
import { useApi } from "@/api/use-api"
import type { ContextQuality } from "@/api/types"
import { EmptyState, Mono, SectionTitle, Stat } from "@/components/app/page"
import { num } from "@/lib/format"
import { cn } from "@/lib/utils"
import { fileHref } from "@/pages/code/shared"

function kb(b: number) {
  return b >= 1024 * 1024
    ? `${(b / 1024 / 1024).toFixed(1)} MB`
    : b >= 1024
      ? `${(b / 1024).toFixed(1)} KB`
      : `${b} B`
}

function date(ms: number) {
  return new Date(ms).toLocaleDateString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
  })
}

interface Point {
  at: number
  value: number
  note?: string
}

/** One series over time: a 2px line on a recessive grid, crosshair and tooltip on hover. */
function Trend({
  title,
  points,
  format,
}: {
  title: string
  points: Point[]
  format: (v: number) => string
}) {
  const [hover, setHover] = useState<number | null>(null)
  const W = 560
  const H = 140
  const P = { l: 8, r: 8, t: 10, b: 20 }
  const geo = useMemo(() => {
    if (points.length < 2) return null
    const t0 = points[0].at
    const t1 = points[points.length - 1].at
    const max = Math.max(...points.map((p) => p.value)) || 1
    const x = (t: number) =>
      P.l + ((t - t0) / Math.max(1, t1 - t0)) * (W - P.l - P.r)
    const y = (v: number) => P.t + (1 - v / max) * (H - P.t - P.b)
    const xy = points.map((p) => [x(p.at), y(p.value)] as const)
    // Steps: a size holds until the next commit changes it.
    let d = `M${xy[0][0]},${xy[0][1]}`
    for (let i = 1; i < xy.length; i++) d += `H${xy[i][0]}V${xy[i][1]}`
    const area = `${d}V${H - P.b}H${xy[0][0]}Z`
    return { xy, d, area, max }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [points])
  if (!geo)
    return (
      <div className="rounded-xl border bg-card p-4 text-xs text-muted-foreground">
        {title}: not enough history yet.
      </div>
    )
  const h = hover !== null ? points[hover] : points[points.length - 1]
  return (
    <div className="flex min-w-0 flex-col gap-2 rounded-xl border bg-card p-4">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-[13px] font-medium">{title}</span>
        <span className="font-mono text-sm">{format(h.value)}</span>
      </div>
      <div className="relative">
        <svg
          viewBox={`0 0 ${W} ${H}`}
          className="h-36 w-full overflow-visible"
          preserveAspectRatio="none"
          onMouseLeave={() => setHover(null)}
          onMouseMove={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            const px = ((e.clientX - r.left) / r.width) * W
            let best = 0
            for (let i = 1; i < geo.xy.length; i++)
              if (Math.abs(geo.xy[i][0] - px) < Math.abs(geo.xy[best][0] - px))
                best = i
            setHover(best)
          }}
        >
          <line
            x1={P.l}
            x2={W - P.r}
            y1={H - P.b}
            y2={H - P.b}
            className="stroke-border"
            strokeWidth={1}
            vectorEffect="non-scaling-stroke"
          />
          <line
            x1={P.l}
            x2={W - P.r}
            y1={P.t}
            y2={P.t}
            className="stroke-border"
            strokeDasharray="2 3"
            strokeWidth={1}
            vectorEffect="non-scaling-stroke"
          />
          <path d={geo.area} className="fill-foreground/5" />
          <path
            d={geo.d}
            fill="none"
            className="stroke-foreground"
            strokeWidth={2}
            vectorEffect="non-scaling-stroke"
          />
          {hover !== null && (
            <line
              x1={geo.xy[hover][0]}
              x2={geo.xy[hover][0]}
              y1={P.t}
              y2={H - P.b}
              className="stroke-muted-foreground"
              strokeWidth={1}
              vectorEffect="non-scaling-stroke"
            />
          )}
        </svg>
        {hover !== null && (
          <div
            className="pointer-events-none absolute top-0 z-10 max-w-64 -translate-x-1/2 rounded-md border bg-popover px-2.5 py-1.5 text-[11px] shadow-sm"
            style={{ left: `${(geo.xy[hover][0] / W) * 100}%` }}
          >
            <div className="font-mono">{format(points[hover].value)}</div>
            <div className="text-muted-foreground">
              {date(points[hover].at)}
            </div>
            {points[hover].note && (
              <div className="truncate text-muted-foreground">
                {points[hover].note}
              </div>
            )}
          </div>
        )}
        <span className="absolute top-0 left-0 text-[10px] text-muted-foreground">
          {format(geo.max)}
        </span>
      </div>
      <div className="flex justify-between text-[10px] text-muted-foreground">
        <span>{date(points[0].at)}</span>
        <span>{date(points[points.length - 1].at)}</span>
      </div>
    </div>
  )
}

function Parts({ q }: { q: ContextQuality }) {
  return (
    <ul className="flex flex-col divide-y rounded-xl border bg-card">
      {q.parts.map((p) => (
        <li
          key={p.key}
          className="flex items-center gap-4 px-4 py-2.5 text-[13px]"
        >
          <span className="w-28 shrink-0 font-medium">{p.label}</span>
          <div className="h-1.5 w-32 shrink-0 overflow-hidden rounded-full bg-muted">
            <div
              className={cn(
                "h-full rounded-full",
                p.score >= 75
                  ? "bg-foreground"
                  : p.score >= 40
                    ? "bg-foreground/60"
                    : "bg-destructive"
              )}
              style={{ width: `${Math.max(2, p.score)}%` }}
            />
          </div>
          <span className="w-8 shrink-0 text-right font-mono text-xs">
            {p.score}
          </span>
          <span className="w-44 shrink-0 font-mono text-xs text-muted-foreground">
            {p.value}
          </span>
          <span className="min-w-0 flex-1 text-xs text-muted-foreground">
            {p.hint}
          </span>
        </li>
      ))}
    </ul>
  )
}

export function QualityTab({ projectId }: { projectId: string | null }) {
  const res = useApi(() => api.contextQuality(projectId), [projectId])
  const q = res.data
  // The size trend is read from git in the background: check back until it lands.
  const pending = q?.size_history_pending ?? false
  const reload = res.reload
  useEffect(() => {
    if (!pending) return
    const t = window.setTimeout(reload, 4000)
    return () => window.clearTimeout(t)
  }, [pending, reload, q])
  if (!q)
    return res.error ? (
      <EmptyState icon={GaugeIcon} title="Couldn't measure context quality">
        {res.error}
      </EmptyState>
    ) : (
      <div className="flex items-center gap-2 text-sm text-muted-foreground">
        <Loader2Icon className="size-4 animate-spin" /> Measuring…
      </div>
    )

  const top = q.agents[0]
  const sizes = q.size_history ?? []
  const prev = q.history.length > 1 ? q.history[q.history.length - 2] : null
  return (
    <div className="flex flex-col gap-6">
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Context quality"
          icon={GaugeIcon}
          tone={
            q.now.score >= 75
              ? "success"
              : q.now.score >= 50
                ? "default"
                : "warning"
          }
          value={`${q.now.score} / 100`}
          hint={
            prev
              ? `${q.now.score - prev.score >= 0 ? "+" : ""}${q.now.score - prev.score} since ${prev.day}`
              : "first snapshot today"
          }
        />
        <Stat
          label="Loaded every session"
          value={`${num(q.now.tokens_max)} tokens`}
          hint={
            top
              ? `${top.name}: ${kb(top.standing_bytes)} in ${top.standing_files.length} file${top.standing_files.length === 1 ? "" : "s"}`
              : "no instructions"
          }
        />
        <Stat
          label="On demand"
          value={kb(q.now.bytes_on_demand)}
          hint="skills and commands, loaded when used"
        />
        <Stat
          label="Rules enforced"
          value={`${num(q.now.enforced)} / ${num(q.now.rules)}`}
          hint={`${num(q.now.violations)} broken in the code now`}
        />
      </div>

      <div className="flex flex-col gap-3">
        <SectionTitle>Score</SectionTitle>
        <Parts q={q} />
      </div>

      <div className="flex flex-col gap-3">
        <SectionTitle>Size over time</SectionTitle>
        {q.size_history_pending ? (
          <div className="flex items-center gap-2 text-sm text-muted-foreground">
            <Loader2Icon className="size-4 animate-spin" /> Reading instruction
            history from git…
          </div>
        ) : (
          <div className="grid gap-4 lg:grid-cols-2">
            <Trend
              title="Loaded every session"
              format={kb}
              points={sizes.map((s) => ({
                at: s.at,
                value: s.standing_bytes,
                note: s.subject,
              }))}
            />
            <Trend
              title="All instruction files"
              format={kb}
              points={sizes.map((s) => ({
                at: s.at,
                value: s.total_bytes,
                note: `${s.files} files · ${s.subject}`,
              }))}
            />
          </div>
        )}
        {q.history.length > 1 && (
          <Trend
            title="Quality score"
            format={(v) => `${Math.round(v)}`}
            points={q.history.map((s) => ({ at: s.at, value: s.score }))}
          />
        )}
      </div>

      <div className="flex flex-col gap-3">
        <SectionTitle>Per agent</SectionTitle>
        <div className="overflow-x-auto rounded-xl border bg-card">
          <table className="w-full text-[13px]">
            <thead className="text-left text-xs text-muted-foreground">
              <tr className="border-b">
                <th className="px-4 py-2 font-normal">Agent</th>
                <th className="px-3 py-2 text-right font-normal">
                  Every session
                </th>
                <th className="px-3 py-2 text-right font-normal">Tokens</th>
                <th className="px-3 py-2 text-right font-normal">In folders</th>
                <th className="px-3 py-2 text-right font-normal">On demand</th>
                <th className="px-3 py-2 text-right font-normal">Rules</th>
                <th className="px-3 py-2 text-right font-normal">Missing</th>
              </tr>
            </thead>
            <tbody className="divide-y">
              {q.agents.map((a) => (
                <tr key={a.id}>
                  <td className="px-4 py-1.5">{a.name}</td>
                  <td className="px-3 py-1.5 text-right font-mono">
                    {kb(a.standing_bytes)}
                  </td>
                  <td className="px-3 py-1.5 text-right font-mono">
                    {num(a.standing_tokens)}
                  </td>
                  <td className="px-3 py-1.5 text-right font-mono">
                    {a.scoped_bytes ? kb(a.scoped_bytes) : ""}
                  </td>
                  <td className="px-3 py-1.5 text-right font-mono">
                    {a.on_demand_files
                      ? `${kb(a.on_demand_bytes)} · ${a.on_demand_files}`
                      : ""}
                  </td>
                  <td className="px-3 py-1.5 text-right font-mono">
                    {num(a.rules)}
                  </td>
                  <td
                    className={cn(
                      "px-3 py-1.5 text-right font-mono",
                      a.missing > 0 && "text-destructive"
                    )}
                  >
                    {a.missing || ""}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>

      {q.detail.duplicates.length > 0 && (
        <div className="flex flex-col gap-3">
          <SectionTitle>Repeated rules</SectionTitle>
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {q.detail.duplicates.map((d, i) => (
              <li
                key={i}
                className="flex items-baseline gap-3 px-4 py-2 text-[13px]"
              >
                <span className="w-16 shrink-0 font-mono text-xs text-muted-foreground">
                  {d.copies}×
                </span>
                <span className="min-w-0 flex-1">{d.text}</span>
                <span className="flex max-w-[40%] shrink-0 flex-col items-end">
                  {d.sources.slice(0, 3).map((s) => (
                    <Link
                      key={`${s.path}:${s.line}`}
                      to={fileHref(s.path, s.line)}
                      className="truncate font-mono text-[11px] text-muted-foreground hover:text-foreground"
                    >
                      {s.path}:{s.line}
                    </Link>
                  ))}
                </span>
              </li>
            ))}
          </ul>
        </div>
      )}

      {q.detail.vague.length > 0 && (
        <div className="flex flex-col gap-3">
          <SectionTitle>Vague rules</SectionTitle>
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {q.detail.vague.map((v, i) => (
              <li
                key={i}
                className="flex items-baseline gap-3 px-4 py-2 text-[13px]"
              >
                <span className="min-w-0 flex-1">{v.text}</span>
                {v.sources[0] && (
                  <Link
                    to={fileHref(v.sources[0].path, v.sources[0].line)}
                    className="max-w-[40%] shrink-0 truncate font-mono text-[11px] text-muted-foreground hover:text-foreground"
                  >
                    {v.sources[0].path}:{v.sources[0].line}
                  </Link>
                )}
              </li>
            ))}
          </ul>
        </div>
      )}

      {q.history.length > 0 && (
        <div className="flex flex-col gap-3">
          <SectionTitle>Daily snapshots</SectionTitle>
          <div className="overflow-x-auto rounded-xl border bg-card">
            <table className="w-full text-[13px]">
              <thead className="text-left text-xs text-muted-foreground">
                <tr className="border-b">
                  <th className="px-4 py-2 font-normal">Day</th>
                  <th className="px-3 py-2 text-right font-normal">Score</th>
                  <th className="px-3 py-2 text-right font-normal">Tokens</th>
                  <th className="px-3 py-2 text-right font-normal">Rules</th>
                  <th className="px-3 py-2 text-right font-normal">Enforced</th>
                  <th className="px-3 py-2 text-right font-normal">Stale</th>
                  <th className="px-3 py-2 text-right font-normal">
                    Violations
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y">
                {[...q.history]
                  .reverse()
                  .slice(0, 30)
                  .map((s) => (
                    <tr key={s.day}>
                      <td className="px-4 py-1.5">
                        <Mono>{s.day}</Mono>
                      </td>
                      <td className="px-3 py-1.5 text-right font-mono">
                        {s.score}
                      </td>
                      <td className="px-3 py-1.5 text-right font-mono">
                        {num(s.tokens_max)}
                      </td>
                      <td className="px-3 py-1.5 text-right font-mono">
                        {num(s.rules)}
                      </td>
                      <td className="px-3 py-1.5 text-right font-mono">
                        {num(s.enforced)}
                      </td>
                      <td className="px-3 py-1.5 text-right font-mono">
                        {s.stale}
                      </td>
                      <td className="px-3 py-1.5 text-right font-mono">
                        {s.violations}
                      </td>
                    </tr>
                  ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  )
}
