import {
  useDeferredValue,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react"
import { useSearchParams } from "react-router"
import {
  AppWindowIcon,
  ArrowDownLeftIcon,
  ArrowUpRightIcon,
  BoxIcon,
  CalendarClockIcon,
  ContainerIcon,
  DatabaseIcon,
  LayersIcon,
  MonitorIcon,
  RadioIcon,
  SearchIcon,
  ServerIcon,
  SmartphoneIcon,
  WorkflowIcon,
  WrenchIcon,
  ZapIcon,
  type LucideIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type { ServiceLink, ServiceUnit, Topology, UnitKind } from "@/api/types"
import { useApi } from "@/api/use-api"
import {
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import { SidePanel } from "@/components/app/panels"
import { Badge } from "@/components/ui/badge"
import { Card } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Skeleton } from "@/components/ui/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { LocalServices } from "@/components/app/local-services"
import { num } from "@/lib/format"
import { cn } from "@/lib/utils"
import { oneOf } from "@/lib/params"
import { Pressable } from "@/components/ui/pressable"

const KIND: Record<UnitKind, { label: string; icon: LucideIcon }> = {
  "web-app": { label: "Web app", icon: AppWindowIcon },
  "mobile-app": { label: "Mobile app", icon: SmartphoneIcon },
  "desktop-app": { label: "Desktop app", icon: MonitorIcon },
  tool: { label: "Tool", icon: WrenchIcon },
  service: { label: "Service", icon: ServerIcon },
  job: { label: "Job", icon: CalendarClockIcon },
  lambda: { label: "Lambda", icon: ZapIcon },
  database: { label: "Database", icon: DatabaseIcon },
  cache: { label: "Cache", icon: LayersIcon },
  queue: { label: "Queue", icon: RadioIcon },
  container: { label: "Container", icon: ContainerIcon },
}

/** Diagram columns, left to right: who calls, what runs on a trigger, what serves, what stores. */
const COLUMNS: { title: string; kinds: UnitKind[] }[] = [
  {
    title: "Apps & tools",
    kinds: ["web-app", "mobile-app", "desktop-app", "tool"],
  },
  { title: "Jobs & lambdas", kinds: ["job", "lambda"] },
  { title: "Services & APIs", kinds: ["service"] },
  {
    title: "Data & infrastructure",
    kinds: ["database", "cache", "queue", "container"],
  },
]

const FILTERS = ["All", "Apps", "Services", "Lambdas", "Jobs", "Infra"] as const
type Filter = (typeof FILTERS)[number]
const FILTER_KINDS: Record<Filter, UnitKind[] | null> = {
  All: null,
  Apps: ["web-app", "mobile-app", "desktop-app", "tool"],
  Services: ["service"],
  Lambdas: ["lambda"],
  Jobs: ["job"],
  Infra: ["database", "cache", "queue", "container"],
}

/** A box in the diagram: one unit, or a fleet of lambdas sharing a folder. */
interface DiagramNode {
  id: string
  column: number
  label: string
  kind: UnitKind
  sub: string
  units: ServiceUnit[]
}

interface DiagramEdge {
  from: string
  to: string
  kind: ServiceLink["kind"]
  /** Contracts (api) or declarations behind it, summed over a fleet. */
  count: number
  /** Units in a fleet that have the link. */
  members: number
}

const fleetId = (group: string) => `fleet:${group}`
const shortDir = (dir: string) => dir.split("/").slice(-2).join("/")

function nodeOf(u: ServiceUnit, fleets: Set<string>) {
  return u.kind === "lambda" && u.group && fleets.has(u.group)
    ? fleetId(u.group)
    : u.id
}

function buildDiagram(t: Topology) {
  // Lambdas sharing a folder are one box; a lone handler stays its own.
  const perGroup = new Map<string, number>()
  for (const u of t.units)
    if (u.kind === "lambda" && u.group)
      perGroup.set(u.group, (perGroup.get(u.group) ?? 0) + 1)
  const fleets = new Set([...perGroup].filter(([, n]) => n > 2).map(([g]) => g))

  const nodes = new Map<string, DiagramNode>()
  for (const u of t.units) {
    const id = nodeOf(u, fleets)
    const column = COLUMNS.findIndex((c) => c.kinds.includes(u.kind))
    const n = nodes.get(id)
    if (n) {
      n.units.push(u)
      continue
    }
    const fleet = id.startsWith("fleet:")
    nodes.set(id, {
      id,
      column: column < 0 ? 0 : column,
      label: fleet ? shortDir(u.group ?? "") : u.name,
      kind: u.kind,
      sub: "",
      units: [u],
    })
  }
  for (const n of nodes.values()) {
    const u = n.units[0]
    if (n.id.startsWith("fleet:")) {
      const scheduled = n.units.filter((x) =>
        x.trigger?.startsWith("schedule")
      ).length
      n.sub = `${n.units.length} lambdas${scheduled ? ` · ${scheduled} scheduled` : ""}`
    } else {
      n.sub = [
        u.runtime,
        u.deploy.filter((d) => !d.startsWith("image:")).join(" · ") ||
          u.deploy[0]?.replace("image:", ""),
      ]
        .filter(Boolean)
        .join(" · ")
    }
  }

  const unitNode = new Map(t.units.map((u) => [u.id, nodeOf(u, fleets)]))
  const edges = new Map<string, DiagramEdge>()
  for (const l of t.links) {
    const from = unitNode.get(l.from)
    const to = unitNode.get(l.to)
    if (!from || !to || from === to) continue
    const key = `${from}>${to}>${l.kind}`
    const e = edges.get(key) ?? { from, to, kind: l.kind, count: 0, members: 0 }
    e.count += l.count
    e.members += 1
    edges.set(key, e)
  }
  // Hide units with nothing to show: an empty Dockerfile at the root with no links stays in the list.
  const linked = new Set([...edges.values()].flatMap((e) => [e.from, e.to]))
  const columns = COLUMNS.map((_, i) =>
    [...nodes.values()]
      .filter(
        (n) =>
          n.column === i &&
          (linked.has(n.id) ||
            n.units.some((u) => u.files > 0 || u.provides > 0) ||
            n.units[0].kind !== "service")
      )
      .sort(
        (a, b) =>
          (linked.has(b.id) ? 1 : 0) - (linked.has(a.id) ? 1 : 0) ||
          b.units.length - a.units.length ||
          a.label.localeCompare(b.label)
      )
  )
  return { nodes, edges: [...edges.values()], columns, unitNode }
}

export function ServicesPage() {
  const codeVersion = useHub((s) => s.codeVersion)
  const { data, error, loading } = useApi(() => api.services(), [codeVersion])
  const [params, setParams] = useSearchParams()
  const selected = params.get("unit")
  const select = (id: string | null) => {
    const next = new URLSearchParams(params)
    if (id) next.set("unit", id)
    else next.delete("unit")
    setParams(next, { replace: true })
  }
  const diagram = useMemo(() => (data ? buildDiagram(data) : null), [data])

  const count = (kinds: UnitKind[]) =>
    data ? data.units.filter((u) => kinds.includes(u.kind)).length : 0
  return (
    <Page>
      <PageHeader title="Services" />
      {error && !data && (
        <EmptyState icon={WorkflowIcon} title="Couldn't map the services">
          {error}
        </EmptyState>
      )}
      {loading && !data && <Skeleton className="h-[480px] rounded-xl" />}
      <LocalServices />
      {data && diagram && (
        <>
          <div className="grid grid-cols-2 gap-3 md:grid-cols-5">
            <Stat
              label="Apps & tools"
              value={count(["web-app", "mobile-app", "desktop-app", "tool"])}
              icon={AppWindowIcon}
            />
            <Stat
              label="Services"
              value={count(["service"])}
              icon={ServerIcon}
              hint={`${num(data.units.reduce((a, u) => a + u.provides, 0))} APIs provided`}
            />
            <Stat
              label="Lambdas"
              value={count(["lambda"])}
              icon={ZapIcon}
              hint={`${data.units.filter((u) => u.kind === "lambda" && u.trigger?.startsWith("schedule")).length} on a schedule`}
            />
            <Stat
              label="Jobs & infra"
              value={count(["job", "database", "cache", "queue", "container"])}
              icon={DatabaseIcon}
            />
            <Stat
              label="Connections"
              value={data.links.length}
              icon={WorkflowIcon}
              hint={`mapped in ${data.duration_ms} ms`}
            />
          </div>
          {data.units.length === 0 ? (
            <EmptyState icon={BoxIcon} title="No deployable units found">
              gittem looks for Dockerfiles, compose services, app manifests
              (package.json, .csproj) and lambda handlers.
            </EmptyState>
          ) : (
            <Diagram diagram={diagram} selected={selected} onSelect={select} />
          )}
          <UnitTable
            topology={data}
            diagram={diagram}
            selected={selected}
            onSelect={select}
          />
          <SidePanel flat className="w-[380px] 2xl:w-[440px]">
            {selected && diagram.nodes.get(selected) ? (
              <NodeDetails
                node={diagram.nodes.get(selected)!}
                topology={data}
                diagram={diagram}
                onSelect={select}
              />
            ) : selected && data.units.find((u) => u.id === selected) ? (
              <NodeDetails
                node={{
                  ...diagram.nodes.get(diagram.unitNode.get(selected)!)!,
                  id: selected,
                  units: [data.units.find((u) => u.id === selected)!],
                }}
                topology={data}
                diagram={diagram}
                onSelect={select}
              />
            ) : (
              <EmptyState icon={WorkflowIcon} title="Pick a unit">
                See how it ships, what starts it, which APIs it calls and who
                calls it: what a change to it can break.
              </EmptyState>
            )}
          </SidePanel>
        </>
      )}
    </Page>
  )
}

function Diagram({
  diagram,
  selected,
  onSelect,
}: {
  diagram: ReturnType<typeof buildDiagram>
  selected: string | null
  onSelect: (id: string | null) => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const refs = useRef(new Map<string, HTMLElement>())
  const [paths, setPaths] = useState<{ e: DiagramEdge; d: string }[]>([])
  const [size, setSize] = useState({ w: 0, h: 0 })
  const [hover, setHover] = useState<string | null>(null)
  const focus =
    hover ?? (selected && diagram.nodes.has(selected) ? selected : null)

  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    const measure = () => {
      const o = el.getBoundingClientRect()
      setSize({ w: o.width, h: o.height })
      const at = (id: string) => {
        const n = refs.current.get(id)
        if (!n) return null
        const r = n.getBoundingClientRect()
        return {
          l: r.left - o.left,
          r: r.right - o.left,
          y: r.top - o.top + r.height / 2,
        }
      }
      const out: { e: DiagramEdge; d: string }[] = []
      for (const e of diagram.edges) {
        const a = at(e.from)
        const b = at(e.to)
        const na = diagram.nodes.get(e.from)
        const nb = diagram.nodes.get(e.to)
        if (!a || !b || !na || !nb) continue
        const ca = na.column
        const cb = nb.column
        let d: string
        if (ca === cb) {
          // Same column: loop out to the right and back.
          const x = Math.max(a.r, b.r)
          const bulge = 28 + Math.min(40, Math.abs(a.y - b.y) / 6)
          d = `M${a.r},${a.y} C${x + bulge},${a.y} ${x + bulge},${b.y} ${b.r},${b.y}`
        } else if (ca < cb) {
          const mx = (a.r + b.l) / 2
          d = `M${a.r},${a.y} C${mx},${a.y} ${mx},${b.y} ${b.l},${b.y}`
        } else {
          const mx = (b.r + a.l) / 2
          d = `M${a.l},${a.y} C${mx},${a.y} ${mx},${b.y} ${b.r},${b.y}`
        }
        out.push({ e, d })
      }
      setPaths(out)
    }
    measure()
    const ro = new ResizeObserver(measure)
    ro.observe(el)
    return () => ro.disconnect()
  }, [diagram])

  const lit = (e: DiagramEdge) => !focus || e.from === focus || e.to === focus
  const near = useMemo(() => {
    if (!focus) return null
    const s = new Set([focus])
    for (const e of diagram.edges)
      if (e.from === focus || e.to === focus) s.add(e.from).add(e.to)
    return s
  }, [focus, diagram])

  return (
    <Card className="overflow-hidden p-0">
      <div
        ref={box}
        className="relative grid grid-cols-4 gap-x-8 p-4 xl:gap-x-12 xl:p-5"
      >
        <svg
          className="pointer-events-none absolute inset-0"
          width={size.w}
          height={size.h}
          aria-hidden
        >
          {paths.map(({ e, d }, i) => (
            <path
              key={i}
              d={d}
              fill="none"
              strokeDasharray={e.kind === "api" ? undefined : "4 3"}
              className={cn(
                "transition-[stroke,opacity]",
                lit(e)
                  ? focus
                    ? "stroke-foreground/70"
                    : "stroke-muted-foreground/40"
                  : "stroke-muted-foreground/10"
              )}
              strokeWidth={Math.min(4, 1 + Math.log2(1 + e.count) * 0.45)}
            />
          ))}
        </svg>
        {COLUMNS.map((c, i) => (
          <div key={c.title} className="relative flex flex-col gap-2">
            <div className="mb-1 text-[11px] font-medium tracking-wide text-muted-foreground uppercase">
              {c.title}
            </div>
            {diagram.columns[i].length === 0 && (
              <div className="text-xs text-muted-foreground">None found</div>
            )}
            {diagram.columns[i].map((n) => {
              const Icon = KIND[n.kind].icon
              return (
                <Pressable
                  key={n.id}
                  ref={(el) => {
                    if (el) refs.current.set(n.id, el)
                    else refs.current.delete(n.id)
                  }}
                  onClick={() => onSelect(selected === n.id ? null : n.id)}
                  onPointerEnter={() => setHover(n.id)}
                  onPointerLeave={() => setHover(null)}
                  className={cn(
                    "flex items-center gap-2.5 rounded-lg border bg-card px-2.5 py-2 text-left transition-[opacity,border-color,background-color]",
                    "hover:border-foreground/30",
                    selected === n.id && "border-foreground/50 bg-muted",
                    near && !near.has(n.id) && "opacity-35"
                  )}
                >
                  <span className="hidden size-7 shrink-0 items-center justify-center rounded-md border bg-muted/50 2xl:flex">
                    <Icon className="size-3.5" />
                  </span>
                  <span className="min-w-0">
                    <span className="block truncate text-[13px] font-medium">
                      {n.label}
                    </span>
                    <span className="block truncate text-[11px] text-muted-foreground">
                      {n.sub || KIND[n.kind].label}
                    </span>
                  </span>
                </Pressable>
              )
            })}
          </div>
        ))}
      </div>
      <div className="flex items-center gap-4 border-t px-5 py-2.5 text-[11px] text-muted-foreground">
        <span className="flex items-center gap-1.5">
          <span className="h-px w-5 bg-muted-foreground" /> calls an API
          (thicker = more endpoints)
        </span>
        <span className="flex items-center gap-1.5">
          <span className="w-5 border-t border-dashed border-muted-foreground" />{" "}
          depends on (compose)
        </span>
        <span className="ml-auto">
          Hover or pick a box to trace its connections
        </span>
      </div>
    </Card>
  )
}

function UnitTable({
  topology,
  diagram,
  selected,
  onSelect,
}: {
  topology: Topology
  diagram: ReturnType<typeof buildDiagram>
  selected: string | null
  onSelect: (id: string) => void
}) {
  const [filter, setFilter] = useState<Filter>("All")
  const [q, setQ] = useState("")
  const dq = useDeferredValue(q.trim().toLowerCase())
  const degree = useMemo(() => {
    const out = new Map<string, number>()
    const inn = new Map<string, number>()
    for (const l of topology.links) {
      out.set(l.from, (out.get(l.from) ?? 0) + 1)
      inn.set(l.to, (inn.get(l.to) ?? 0) + 1)
    }
    return { out, inn }
  }, [topology])
  const rows = topology.units.filter((u) => {
    const kinds = FILTER_KINDS[filter]
    if (kinds && !kinds.includes(u.kind)) return false
    return (
      !dq ||
      u.name.toLowerCase().includes(dq) ||
      u.root.toLowerCase().includes(dq) ||
      (u.trigger ?? "").toLowerCase().includes(dq)
    )
  })
  return (
    <div className="flex flex-col gap-3">
      <SectionTitle>All units</SectionTitle>
      <div className="flex flex-wrap items-center gap-3">
        <Tabs
          value={filter}
          onValueChange={(v) => setFilter(oneOf(String(v), FILTERS, "All"))}
        >
          <TabsList>
            {FILTERS.map((f) => (
              <TabsTrigger key={f} value={f}>
                {f}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <div className="relative max-w-xs flex-1">
          <SearchIcon className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder="Filter by name, folder, trigger…"
            className="pl-9"
          />
        </div>
        <span className="text-xs text-muted-foreground">
          {num(rows.length)} units
        </span>
      </div>
      <Card className="py-0">
        <Table className="table-fixed" containerClassName="overflow-hidden">
          <TableHeader>
            <TableRow>
              <TableHead className="pl-4">Unit</TableHead>
              <TableHead className="w-28">Kind</TableHead>
              <TableHead className="w-[22%]">Runs as</TableHead>
              <TableHead className="w-[18%]">Trigger</TableHead>
              <TableHead className="w-14 text-right">Calls</TableHead>
              <TableHead className="w-20 pr-4 text-right">Called by</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((u) => {
              const Icon = KIND[u.kind].icon
              const node = diagram.unitNode.get(u.id)
              return (
                <TableRow
                  key={u.id}
                  onClick={() => onSelect(u.id)}
                  className={cn(
                    "cursor-pointer",
                    (selected === u.id || selected === node) &&
                      "bg-muted hover:bg-muted"
                  )}
                >
                  <TableCell className="max-w-0 pl-4">
                    <Pressable
                      aria-pressed={selected === u.id || selected === node}
                      onClick={(e) => {
                        e.stopPropagation()
                        onSelect(u.id)
                      }}
                      className="block max-w-full truncate rounded-sm text-left font-medium outline-hidden focus-visible:ring-2 focus-visible:ring-ring"
                    >
                      {u.name}
                    </Pressable>
                    <div className="truncate font-mono text-[11px] text-muted-foreground">
                      {u.root || u.entry}
                    </div>
                  </TableCell>
                  <TableCell>
                    <span className="inline-flex items-center gap-1.5 text-xs">
                      <Icon className="size-3.5 text-muted-foreground" />
                      {KIND[u.kind].label}
                    </span>
                  </TableCell>
                  <TableCell className="truncate text-xs text-muted-foreground">
                    {[u.runtime, ...u.deploy].filter(Boolean).join(" · ")}
                  </TableCell>
                  <TableCell className="truncate font-mono text-[11px] text-muted-foreground">
                    {u.trigger ?? "—"}
                  </TableCell>
                  <TableCell className="text-right font-mono tabular-nums">
                    {degree.out.get(u.id) ?? 0}
                  </TableCell>
                  <TableCell className="pr-4 text-right font-mono tabular-nums">
                    {degree.inn.get(u.id) ?? 0}
                  </TableCell>
                </TableRow>
              )
            })}
          </TableBody>
        </Table>
      </Card>
    </div>
  )
}

function NodeDetails({
  node,
  topology,
  diagram,
  onSelect,
}: {
  node: DiagramNode
  topology: Topology
  diagram: ReturnType<typeof buildDiagram>
  onSelect: (id: string) => void
}) {
  const ids = new Set(node.units.map((u) => u.id))
  const name = (id: string) =>
    topology.units.find((u) => u.id === id)?.name ?? id
  const target = (id: string) => diagram.unitNode.get(id) ?? id
  // Callees and callers, per unit on the other side, with the contracts behind each link.
  const group = (links: ServiceLink[], side: "from" | "to") => {
    const m = new Map<
      string,
      {
        id: string
        kinds: Set<string>
        count: number
        members: number
        via: string[]
      }
    >()
    for (const l of links) {
      const other = l[side]
      const key = target(other)
      const g = m.get(key) ?? {
        id: key,
        kinds: new Set(),
        count: 0,
        members: 0,
        via: [],
      }
      g.kinds.add(l.kind)
      g.count += l.count
      g.members += 1
      for (const v of l.via)
        if (g.via.length < 6 && !g.via.includes(v)) g.via.push(v)
      m.set(key, g)
    }
    return [...m.values()].sort((a, b) => b.count - a.count)
  }
  const calls = group(
    topology.links.filter((l) => ids.has(l.from) && !ids.has(l.to)),
    "to"
  )
  const callers = group(
    topology.links.filter((l) => ids.has(l.to) && !ids.has(l.from)),
    "from"
  )
  const u = node.units[0]
  const fleet = node.units.length > 1
  const Icon = KIND[node.kind].icon
  const label = (id: string) => diagram.nodes.get(id)?.label ?? name(id)

  return (
    <div className="flex flex-col gap-5 p-4">
      <div className="flex items-start gap-3">
        <span className="flex size-10 shrink-0 items-center justify-center rounded-xl border bg-muted/50">
          <Icon className="size-4" />
        </span>
        <div className="min-w-0">
          <div className="truncate text-base font-semibold">
            {fleet ? node.label : u.name}
          </div>
          <div className="text-xs text-muted-foreground">
            {fleet
              ? `${node.units.length} lambdas in ${u.group}`
              : KIND[u.kind].label}
          </div>
        </div>
      </div>

      {!fleet && (
        <div className="grid grid-cols-2 gap-2 text-xs">
          <Fact label="Runtime">{u.runtime ?? "—"}</Fact>
          <Fact label="Ships as">{u.deploy.join(" · ") || "—"}</Fact>
          <Fact label="Trigger">{u.trigger ?? "—"}</Fact>
          <Fact label="Provides">
            {u.provides ? `${num(u.provides)} APIs` : "—"}
          </Fact>
          <Fact label="Code" wide>
            <Mono className="break-all">{u.root || u.entry}</Mono>
            {u.files > 1 && (
              <span className="text-muted-foreground">
                {" "}
                · {num(u.files)} files
              </span>
            )}
          </Fact>
        </div>
      )}

      <LinkList
        title="Calls"
        icon={ArrowUpRightIcon}
        items={calls}
        label={label}
        onSelect={onSelect}
        empty="Calls no API of another unit."
        fleet={fleet}
      />
      <LinkList
        title="Called by"
        icon={ArrowDownLeftIcon}
        items={callers}
        label={label}
        onSelect={onSelect}
        empty="Nothing in the repo calls it."
        fleet={fleet}
      />

      {fleet && <FleetList units={node.units} onSelect={onSelect} />}
    </div>
  )
}

function Fact({
  label,
  children,
  wide,
}: {
  label: string
  children: ReactNode
  wide?: boolean
}) {
  return (
    <div
      className={cn(
        "rounded-lg border bg-muted/30 px-2.5 py-1.5",
        wide && "col-span-2"
      )}
    >
      <div className="text-muted-foreground">{label}</div>
      <div className="truncate font-medium">{children}</div>
    </div>
  )
}

function LinkList({
  title,
  icon: Icon,
  items,
  label,
  onSelect,
  empty,
  fleet,
}: {
  title: string
  icon: LucideIcon
  items: {
    id: string
    kinds: Set<string>
    count: number
    members: number
    via: string[]
  }[]
  label: (id: string) => string
  onSelect: (id: string) => void
  empty: string
  fleet: boolean
}) {
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-1.5 text-xs font-semibold tracking-wider text-muted-foreground uppercase">
        <Icon className="size-3.5" /> {title}{" "}
        <span className="font-mono font-normal">{items.length}</span>
      </div>
      {items.length === 0 && (
        <div className="text-sm text-muted-foreground">{empty}</div>
      )}
      {items.map((g) => (
        <Pressable
          key={g.id}
          onClick={() => onSelect(g.id)}
          className="flex flex-col gap-1 rounded-lg border bg-muted/20 px-3 py-2 text-left hover:border-foreground/30"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="truncate text-[13px] font-medium">
              {label(g.id)}
            </span>
            <span className="flex shrink-0 items-center gap-1">
              {[...g.kinds].map((k) => (
                <Badge
                  key={k}
                  variant="secondary"
                  className="font-mono text-[10px]"
                >
                  {k === "api"
                    ? `${num(g.count)} API${g.count === 1 ? "" : "s"}`
                    : k}
                </Badge>
              ))}
              {(fleet || g.members > 1) && (
                <Badge variant="outline" className="font-mono text-[10px]">
                  {g.members} units
                </Badge>
              )}
            </span>
          </div>
          {g.via.length > 0 && (
            <div className="flex flex-col gap-0.5 font-mono text-[11px] text-muted-foreground">
              {g.via.slice(0, 4).map((v) => (
                <span key={v} className="truncate">
                  {v}
                </span>
              ))}
            </div>
          )}
        </Pressable>
      ))}
    </div>
  )
}

function FleetList({
  units,
  onSelect,
}: {
  units: ServiceUnit[]
  onSelect: (id: string) => void
}) {
  const [q, setQ] = useState("")
  const rows = units.filter(
    (u) =>
      !q || u.name.includes(q.toLowerCase()) || (u.trigger ?? "").includes(q)
  )
  return (
    <div className="flex flex-col gap-2">
      <div className="text-xs font-semibold tracking-wider text-muted-foreground uppercase">
        Lambdas
      </div>
      <Input
        value={q}
        onChange={(e) => setQ(e.target.value)}
        placeholder={`Filter ${units.length} lambdas…`}
        className="h-8"
      />
      <div className="flex flex-col">
        {rows.slice(0, 200).map((u) => (
          <Pressable
            key={u.id}
            onClick={() => onSelect(u.id)}
            className="flex items-center justify-between gap-2 rounded-md px-2 py-1 text-left hover:bg-muted"
          >
            <span className="truncate font-mono text-xs">{u.name}</span>
            <span className="shrink-0 font-mono text-[10px] text-muted-foreground">
              {u.trigger?.replace("schedule ", "⏱ ") ?? ""}
            </span>
          </Pressable>
        ))}
      </div>
    </div>
  )
}
