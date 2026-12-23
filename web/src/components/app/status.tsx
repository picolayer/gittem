import {
  CheckCircle2Icon,
  CircleDashedIcon,
  CloudIcon,
  LaptopIcon,
  Loader2Icon,
  MonitorIcon,
  ServerIcon,
  XCircleIcon,
  BanIcon,
  type LucideIcon,
} from "lucide-react"

import type { JobStatus, Node, NodeKind } from "@/api/types"
import { disk, mem } from "@/lib/format"
import { cn } from "@/lib/utils"

export const NODE_KIND_ICON: Record<NodeKind, LucideIcon> = {
  laptop: LaptopIcon,
  desktop: MonitorIcon,
  server: ServerIcon,
  cloud: CloudIcon,
}

export function NodeKindIcon({
  kind,
  className,
}: {
  kind: NodeKind
  className?: string
}) {
  const Icon = NODE_KIND_ICON[kind] ?? ServerIcon
  return <Icon className={className} />
}

export function StatusDot({
  tone,
  pulse,
  label,
  className,
}: {
  /** What the colour says, for screen readers and on hover; null when text beside it says it. */
  label: string | null
  tone: "success" | "muted" | "warning" | "destructive" | "primary"
  pulse?: boolean
  className?: string
}) {
  const color = {
    success: "bg-success text-success",
    muted: "bg-muted-foreground/50 text-muted-foreground",
    warning: "bg-warning text-warning",
    destructive: "bg-destructive text-destructive",
    primary: "bg-primary text-primary",
  }[tone]
  return (
    <span
      className={cn(
        "relative inline-block size-2 shrink-0 rounded-full",
        color,
        pulse && "gm-pulse",
        className
      )}
      title={label ?? undefined}
    >
      {label && <span className="sr-only">{label}</span>}
    </span>
  )
}

const JOB_META: Record<
  JobStatus,
  { label: string; icon: LucideIcon; cls: string }
> = {
  queued: {
    label: "Queued",
    icon: CircleDashedIcon,
    cls: "text-muted-foreground border-border bg-muted/40",
  },
  running: {
    label: "Running",
    icon: Loader2Icon,
    cls: "text-foreground border-foreground/20 bg-foreground/[0.06]",
  },
  succeeded: {
    label: "Succeeded",
    icon: CheckCircle2Icon,
    cls: "text-success border-success/30 bg-success/10",
  },
  failed: {
    label: "Failed",
    icon: XCircleIcon,
    cls: "text-destructive border-destructive/30 bg-destructive/10",
  },
  cancelled: {
    label: "Cancelled",
    icon: BanIcon,
    cls: "text-muted-foreground border-border bg-muted/40",
  },
}

export function JobStatusBadge({
  status,
  className,
}: {
  status: JobStatus
  className?: string
}) {
  const m = JOB_META[status] ?? JOB_META.queued
  const Icon = m.icon
  return (
    <span
      className={cn(
        "inline-flex h-5 items-center gap-1 rounded-full border px-2 text-[11px] font-medium whitespace-nowrap",
        m.cls,
        className
      )}
    >
      <Icon className={cn("size-3", status === "running" && "animate-spin")} />
      {m.label}
    </span>
  )
}

export function JobStatusIcon({
  status,
  className,
}: {
  status: JobStatus
  className?: string
}) {
  const m = JOB_META[status] ?? JOB_META.queued
  const Icon = m.icon
  return (
    <Icon
      className={cn(
        "size-4 shrink-0",
        m.cls.split(" ")[0],
        status === "running" && "animate-spin",
        className
      )}
    />
  )
}

export function UsageBar({
  label,
  value,
  detail,
}: {
  label: string
  value: number
  detail?: string
}) {
  const v = Math.max(0, Math.min(100, value))
  const tone =
    v > 85 ? "bg-destructive" : v > 60 ? "bg-warning" : "bg-foreground/70"
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center justify-between text-[11px] text-muted-foreground">
        <span>{label}</span>
        <span className="font-mono tabular-nums">
          {detail ?? `${Math.round(v)}%`}
        </span>
      </div>
      <div className="h-1.5 overflow-hidden rounded-full bg-muted">
        <div
          className={cn(
            "h-full rounded-full transition-[width] duration-700 ease-out",
            tone
          )}
          style={{ width: `${v}%` }}
        />
      </div>
    </div>
  )
}

/** Slots in a usage sparkline: the hub keeps 90 heartbeats (2 s apart, ~3 min). */
const SPARK_SLOTS = 90

/**
 * Usage over the last few minutes as a small area chart, with the current value. A fixed 0–100%
 * scale, so a busy machine looks busy and a quiet one flat, instead of a bar that jumps.
 */
export function UsageSpark({
  label,
  value,
  history,
  detail,
  gittem,
  className,
}: {
  label: string
  value: number
  history?: number[]
  detail?: string
  /** What gittem's own processes use of it, or null when the node doesn't say. */
  gittem?: string | null
  className?: string
}) {
  const v = Math.max(0, Math.min(100, value))
  const tone =
    v > 85 ? "text-destructive" : v > 60 ? "text-warning" : "text-foreground/70"
  const pts = (history?.length ? history : [v]).slice(-SPARK_SLOTS)
  const x0 = SPARK_SLOTS - pts.length
  const y = (p: number) => 100 - Math.max(0, Math.min(100, p)) * 0.96 - 2
  const line = pts
    .map((p, i) => `${i ? "L" : "M"}${x0 + i},${y(p).toFixed(1)}`)
    .join("")
  const area = pts.length > 1 ? `${line}L${SPARK_SLOTS - 1},100L${x0},100Z` : ""
  const avg = pts.reduce((a, b) => a + b, 0) / pts.length
  return (
    <div className={cn("flex flex-col gap-1", className)}>
      <div className="flex items-center justify-between text-[11px] text-muted-foreground">
        <span>{label}</span>
        <span className="font-mono tabular-nums">
          {detail ?? `${Math.round(v)}%`}
          {!detail && pts.length > 5 && (
            <span className="ml-1.5 opacity-60">avg {Math.round(avg)}%</span>
          )}
        </span>
      </div>
      <svg
        viewBox={`0 0 ${SPARK_SLOTS - 1} 100`}
        preserveAspectRatio="none"
        className={cn(
          "h-8 w-full overflow-visible rounded-md bg-muted/40",
          tone
        )}
        role="img"
        aria-label={`${label}: ${Math.round(v)}%, last ${Math.round((pts.length * 2) / 60)} min`}
      >
        <line
          x1="0"
          x2={SPARK_SLOTS - 1}
          y1={y(50)}
          y2={y(50)}
          className="stroke-border"
          strokeDasharray="2 3"
          vectorEffect="non-scaling-stroke"
        />
        {area && <path d={area} fill="currentColor" fillOpacity={0.12} />}
        {pts.length > 1 && (
          <path
            d={line}
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinejoin="round"
            vectorEffect="non-scaling-stroke"
          />
        )}
      </svg>
      {gittem !== undefined && (
        <GittemUses title={GITTEM_PROCESSES}>{gittem}</GittemUses>
      )}
    </div>
  )
}

const GITTEM_PROCESSES =
  "The hub, nodes, MCP servers and hooks, and the checkers and language servers the hub keeps running. Not your builds, jobs or services."

function GittemUses({
  children,
  title,
}: {
  children: string | null
  title?: string
}) {
  return (
    <span
      className="flex items-center gap-1.5 text-[11px] text-muted-foreground"
      title={title}
    >
      <span className="size-1.5 rounded-full bg-foreground/80" />
      {children === null ? (
        "gittem's use not reported"
      ) : (
        <>
          gittem uses{" "}
          <span className="font-mono text-foreground tabular-nums">
            {children}
          </span>
        </>
      )}
    </span>
  )
}

/** CPU, memory and disk of an online node, each with the share gittem itself uses. */
export function NodeUsage({ node: n }: { node: Node }) {
  const cpu = n.gittem_cpu ?? null
  const ram = n.gittem_mem_mb ?? null
  return (
    <>
      <UsageSpark
        label={`CPU · ${n.cpus} cores`}
        value={n.cpu_usage}
        history={n.cpu_history}
        gittem={
          cpu === null ? null : cpu < 0.1 ? "under 0.1%" : `${cpu.toFixed(1)}%`
        }
      />
      <UsageSpark
        label="Memory"
        value={(n.mem_used_mb / Math.max(1, n.mem_total_mb)) * 100}
        history={n.mem_history}
        detail={`${mem(n.mem_used_mb)} / ${mem(n.mem_total_mb)}`}
        gittem={ram === null ? null : mem(ram)}
      />
      <DiskBar node={n} className="col-span-2" />
    </>
  )
}

/** Disk usage with the share gittem itself uses (snapshots, workspaces, cache) highlighted. */
export function DiskBar({
  node,
  className,
}: {
  node: Node
  className?: string
}) {
  const total = node.disk_total_mb ?? 0
  const used = Math.min(node.disk_used_mb ?? 0, total)
  const gittem = Math.min(node.gittem_used_mb ?? 0, used)
  if (total <= 0) {
    return (
      <div
        className={cn(
          "flex items-center justify-between text-[11px] text-muted-foreground",
          className
        )}
      >
        <span>Disk</span>
        <span>not reported by this node</span>
      </div>
    )
  }
  const usedPct = (used / total) * 100
  const gittemPct = (gittem / total) * 100
  const tone =
    usedPct > 90
      ? "bg-destructive/60"
      : usedPct > 75
        ? "bg-warning/60"
        : "bg-muted-foreground/30"
  return (
    <div className={cn("flex flex-col gap-1", className)}>
      <div className="flex items-center justify-between text-[11px] text-muted-foreground">
        <span>Disk</span>
        <span className="font-mono tabular-nums">
          {disk(used)} / {disk(total)}
        </span>
      </div>
      <div className="relative h-1.5 overflow-hidden rounded-full bg-muted">
        <div
          className={cn(
            "absolute inset-y-0 left-0 rounded-full transition-[width] duration-700 ease-out",
            tone
          )}
          style={{ width: `${usedPct}%` }}
        />
        <div
          className="absolute inset-y-0 left-0 rounded-full bg-foreground/80 transition-[width] duration-700 ease-out"
          style={{ width: `${Math.max(gittem > 0 ? 1 : 0, gittemPct)}%` }}
        />
      </div>
      <div className="flex items-center justify-between text-[11px] text-muted-foreground">
        <GittemUses title="gittem's own folder: caches, snapshots, coverage and logs">
          {gittem < 1 ? "under 1 MB" : disk(gittem)}
        </GittemUses>
        <span className="font-mono tabular-nums">
          {disk(Math.max(0, total - used))} free
        </span>
      </div>
    </div>
  )
}

/**
 * A job's command as people want to read it. Wake jobs started by a watch carry a long
 * `export GITTEM_EVENT_…=…;` prefix; show the event kind and the user's own command instead.
 */
export function JobCommand({ command }: { command: string }) {
  const m = /^export GITTEM_EVENT_KIND=(\S+)[^;]*;\s*(.*)$/s.exec(command)
  if (!m) return <>{command}</>
  return (
    <>
      <span
        className="mr-1.5 inline-flex items-center rounded border px-1 py-px font-sans text-[10px] text-muted-foreground"
        title="Started by a watch"
      >
        wake · {m[1].replaceAll("_", " ")}
      </span>
      {m[2]}
    </>
  )
}
