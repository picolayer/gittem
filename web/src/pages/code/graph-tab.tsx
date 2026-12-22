import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import { Link, useSearchParams } from "react-router"
import {
  ArrowDownLeftIcon,
  ArrowUpRightIcon,
  ChevronRightIcon,
  FileCode2Icon,
  FolderIcon,
  FolderOpenIcon,
  HomeIcon,
  MaximizeIcon,
  NetworkIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type { ModuleGraph, ModuleNode } from "@/api/types"
import { useApi } from "@/api/use-api"
import { EmptyState } from "@/components/app/page"
import { SidePanel } from "@/components/app/panels"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { num } from "@/lib/format"
import { langColor, langLabel } from "@/lib/lang"
import { usePrefs } from "@/lib/prefs"
import { cn } from "@/lib/utils"
import { buildSimulation, H, settle, W } from "./graph-forces"
import { fileHref } from "./shared"
import { Pressable } from "@/components/ui/pressable"

interface Placed extends ModuleNode {
  x: number
  y: number
  r: number
  label: string
}

/** The name to show for a node: relative to the folder being viewed, or the outside folder's path. */
function labelOf(n: ModuleNode, dir: string) {
  if (n.kind === "outside") return n.id
  return dir ? n.id.slice(dir.length + 1) : n.id
}

/** Lays out one level. Small enough (≤ 128 nodes) to settle synchronously in a few ms. */
function layout(g: ModuleGraph): Placed[] {
  const maxSym = Math.max(1, ...g.nodes.map((n) => n.symbols))
  const nodes = g.nodes.map((n, i) => {
    const a = (i / Math.max(1, g.nodes.length)) * Math.PI * 2
    const r =
      n.kind === "file"
        ? 5 + 12 * Math.sqrt(n.symbols / maxSym)
        : 9 + 26 * Math.sqrt(n.symbols / maxSym)
    return {
      ...n,
      label: labelOf(n, g.dir),
      r,
      id: n.id,
      x: W / 2 + Math.cos(a) * 260,
      y: H / 2 + Math.sin(a) * 200,
    }
  })
  const links = g.edges.map((e) => ({ ...e }))
  const sim = buildSimulation(nodes, links)
  settle(sim)
  return nodes
}

export function GraphTab({ active = true }: { active?: boolean }) {
  const [params, setParams] = useSearchParams()
  const dir = params.get("dir") ?? ""
  const codeVersion = useHub((s) => s.codeVersion)
  const hideTests = usePrefs((s) => s.hideTests)
  const { data, error, loading } = useApi(
    () => api.moduleGraph(dir, !hideTests),
    [dir, hideTests, codeVersion]
  )
  const [selected, setSelected] = useState<string | null>(null)
  const open = (d: string) => {
    const next = new URLSearchParams(params)
    next.set("tab", "graph")
    if (d) next.set("dir", d)
    else next.delete("dir")
    setParams(next)
    setSelected(null)
  }

  if (error)
    return (
      <EmptyState icon={NetworkIcon} title="Couldn't load the graph">
        {error}
      </EmptyState>
    )

  const shown = data?.dir ?? dir
  const crumbs = shown ? shown.split("/") : []
  const sel = data?.nodes.find((n) => n.id === selected) ?? null

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-4">
      <Card className="relative flex min-h-0 flex-1 flex-col gap-0 overflow-hidden p-0">
        <div className="flex flex-wrap items-center gap-1 border-b px-3 py-2 text-sm">
          <Pressable
            onClick={() => open("")}
            className="flex items-center gap-1.5 rounded px-1.5 py-0.5 hover:bg-muted"
          >
            <HomeIcon className="size-3.5" /> repo
          </Pressable>
          {crumbs.map((c, i) => (
            <span key={i} className="flex items-center gap-1">
              <ChevronRightIcon className="size-3.5 text-muted-foreground" />
              <Pressable
                onClick={() => open(crumbs.slice(0, i + 1).join("/"))}
                className={cn(
                  "rounded px-1.5 py-0.5 font-mono text-[13px] hover:bg-muted",
                  i === crumbs.length - 1 && "font-semibold"
                )}
              >
                {c}
              </Pressable>
            </span>
          ))}
          {data && (
            <span className="ml-auto text-xs text-muted-foreground">
              {num(data.nodes.filter((n) => n.kind !== "outside").length)} items
              {data.hidden > 0 && ` · ${data.hidden} quieter ones not drawn`}
              {data.hidden_tests > 0 &&
                ` · ${num(data.hidden_tests)} test files hidden`}
            </span>
          )}
        </div>
        {loading && !data ? (
          <div className="flex flex-1 items-center justify-center text-sm text-muted-foreground">
            Building graph…
          </div>
        ) : data && data.nodes.length > 0 ? (
          <GraphCanvas
            graph={data}
            selected={selected}
            onSelect={setSelected}
            onOpen={open}
          />
        ) : (
          <div className="flex flex-1 items-center justify-center text-sm text-muted-foreground">
            Nothing indexed in this folder.
          </div>
        )}
        <div className="pointer-events-none absolute bottom-3 left-3 flex max-w-[60%] flex-wrap items-center gap-x-4 gap-y-1 rounded-lg border bg-popover/90 px-3 py-2 text-[11px] text-muted-foreground backdrop-blur">
          <span className="flex items-center gap-1.5">
            <span className="size-3 rounded-full border-2 border-muted-foreground/70 bg-muted-foreground/20" />
            folder
          </span>
          <span className="flex items-center gap-1.5">
            <span className="size-2 rounded-full bg-muted-foreground" /> file
          </span>
          <span className="flex items-center gap-1.5">
            <span className="size-3 rounded-full border border-dashed border-muted-foreground" />
            outside this folder
          </span>
          <span>size = amount of code</span>
          <span>arrow = imports, thicker = more files</span>
          <span>double-click a folder to open it</span>
        </div>
      </Card>

      {active && (
        <SidePanel flat className="w-[340px]">
          {sel && data ? (
            <NodeDetails
              node={sel}
              graph={data}
              onSelect={setSelected}
              onOpen={open}
            />
          ) : (
            <LevelSummary graph={data} onSelect={setSelected} />
          )}
        </SidePanel>
      )}
    </div>
  )
}

function fitView(nodes: Placed[]) {
  if (nodes.length === 0) return { x: 0, y: 0, k: 1 }
  let x0 = Infinity,
    y0 = Infinity,
    x1 = -Infinity,
    y1 = -Infinity
  for (const n of nodes) {
    x0 = Math.min(x0, n.x - n.r - 40)
    x1 = Math.max(x1, n.x + n.r + 40)
    y0 = Math.min(y0, n.y - n.r)
    y1 = Math.max(y1, n.y + n.r + 18)
  }
  const pad = 40
  const k = Math.min(
    (W - pad * 2) / Math.max(1, x1 - x0),
    (H - pad * 2) / Math.max(1, y1 - y0),
    2
  )
  return {
    k,
    x: (W - (x1 - x0) * k) / 2 - x0 * k,
    y: (H - (y1 - y0) * k) / 2 - y0 * k,
  }
}

function GraphCanvas({
  graph,
  selected,
  onSelect,
  onOpen,
}: {
  graph: ModuleGraph
  selected: string | null
  onSelect: (id: string | null) => void
  onOpen: (dir: string) => void
}) {
  const svgRef = useRef<SVGSVGElement>(null)
  const nodes = useMemo(() => layout(graph), [graph])
  const byId = useMemo(() => new Map(nodes.map((n) => [n.id, n])), [nodes])
  const [, setFrame] = useState(0)
  const [hover, setHover] = useState<string | null>(null)
  // The view fits each new level; pan and zoom adjust it until the level changes.
  const [viewState, setViewState] = useState<{
    for: Placed[] | null
    v: { x: number; y: number; k: number }
  }>({ for: null, v: { x: 0, y: 0, k: 1 } })
  const view = viewState.for === nodes ? viewState.v : fitView(nodes)
  const setView = useCallback(
    (
      f: (v: { x: number; y: number; k: number }) => {
        x: number
        y: number
        k: number
      }
    ) =>
      setViewState((s) => ({
        for: nodes,
        v: f(s.for === nodes ? s.v : fitView(nodes)),
      })),
    [nodes]
  )
  const fit = () => setViewState({ for: nodes, v: fitView(nodes) })
  const drag = useRef<
    | { kind: "pan"; sx: number; sy: number; vx: number; vy: number }
    | { kind: "node"; node: Placed; dx: number; dy: number; moved: boolean }
    | null
  >(null)

  const neighbors = useMemo(() => {
    const m = new Map<string, Set<string>>()
    const link = (a: string, b: string) => {
      const set = m.get(a) ?? new Set<string>()
      set.add(b)
      m.set(a, set)
    }
    for (const e of graph.edges) {
      link(e.source, e.target)
      link(e.target, e.source)
    }
    return m
  }, [graph])
  const maxW = Math.max(1, ...graph.edges.map((e) => e.weight))

  useEffect(() => {
    const svg = svgRef.current
    if (!svg) return
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const rect = svg.getBoundingClientRect()
      const sx = ((e.clientX - rect.left) / rect.width) * W
      const sy = ((e.clientY - rect.top) / rect.height) * H
      setView((v) => {
        const k = Math.min(6, Math.max(0.3, v.k * Math.exp(-e.deltaY * 0.0015)))
        return {
          k,
          x: sx - ((sx - v.x) / v.k) * k,
          y: sy - ((sy - v.y) / v.k) * k,
        }
      })
    }
    svg.addEventListener("wheel", onWheel, { passive: false })
    return () => svg.removeEventListener("wheel", onWheel)
  }, [setView])

  /** A point on screen in graph coordinates; null before the graph is drawn. */
  const toGraph = (clientX: number, clientY: number) => {
    const svg = svgRef.current
    if (!svg) return null
    const rect = svg.getBoundingClientRect()
    const sx = ((clientX - rect.left) / rect.width) * W
    const sy = ((clientY - rect.top) / rect.height) * H
    return { gx: (sx - view.x) / view.k, gy: (sy - view.y) / view.k }
  }

  const focus = hover ?? selected
  const near = focus ? neighbors.get(focus) : null
  const lit = (id: string) => !focus || id === focus || !!near?.has(id)
  const bySize = [...nodes].sort((a, b) => b.r - a.r)
  const labelled = new Set(
    (nodes.length <= 45 ? bySize : bySize.slice(0, 25)).map((n) => n.id)
  )

  return (
    <div className="relative min-h-0 flex-1">
      <svg
        ref={svgRef}
        viewBox={`0 0 ${W} ${H}`}
        preserveAspectRatio="xMidYMid meet"
        className="gm-grid-bg h-full min-h-[360px] w-full cursor-grab touch-none select-none active:cursor-grabbing"
        onPointerDown={(e) => {
          if ((e.target as Element).closest("[data-node]")) return
          drag.current = {
            kind: "pan",
            sx: e.clientX,
            sy: e.clientY,
            vx: view.x,
            vy: view.y,
          }
          e.currentTarget.setPointerCapture(e.pointerId)
        }}
        onPointerMove={(e) => {
          const d = drag.current
          if (!d) return
          if (d.kind === "pan") {
            const rect = e.currentTarget.getBoundingClientRect()
            const s = Math.max(W / rect.width, H / rect.height)
            setView((v) => ({
              ...v,
              x: d.vx + (e.clientX - d.sx) * s,
              y: d.vy + (e.clientY - d.sy) * s,
            }))
          } else {
            // Only the dragged node moves: the rest of the layout stays where it is.
            const at = toGraph(e.clientX, e.clientY)
            if (!at) return
            const { gx, gy } = at
            if (
              !d.moved &&
              Math.hypot(gx - d.dx - d.node.x, gy - d.dy - d.node.y) < 3
            )
              return
            d.node.x = gx - d.dx
            d.node.y = gy - d.dy
            d.moved = true
            setFrame((f) => f + 1)
          }
        }}
        onPointerUp={(e) => {
          const d = drag.current
          drag.current = null
          if (d?.kind === "node" && !d.moved)
            onSelect(d.node.id === selected ? null : d.node.id)
          if (
            d?.kind === "pan" &&
            Math.hypot(e.clientX - d.sx, e.clientY - d.sy) < 3
          )
            onSelect(null)
        }}
      >
        <defs>
          {["dim", "lit"].map((k) => (
            <marker
              key={k}
              id={`gm-arrow-${k}`}
              viewBox="0 0 10 10"
              refX="9"
              refY="5"
              markerWidth="5"
              markerHeight="5"
              orient="auto-start-reverse"
            >
              <path
                d="M0,0 L10,5 L0,10 z"
                fill={
                  k === "lit" ? "var(--foreground)" : "var(--muted-foreground)"
                }
                opacity={k === "lit" ? 0.8 : 0.5}
              />
            </marker>
          ))}
        </defs>
        <g transform={`translate(${view.x},${view.y}) scale(${view.k})`}>
          {graph.edges.map((e, i) => {
            const s = byId.get(e.source)
            const t = byId.get(e.target)
            if (!s || !t) return null
            const on = focus && (e.source === focus || e.target === focus)
            const dx = t.x - s.x
            const dy = t.y - s.y
            const len = Math.hypot(dx, dy) || 1
            // Stop at the circles' edges so the arrow is visible; bend a little so A→B and B→A don't overlap.
            const x1 = s.x + (dx / len) * s.r
            const y1 = s.y + (dy / len) * s.r
            const x2 = t.x - (dx / len) * (t.r + 2)
            const y2 = t.y - (dy / len) * (t.r + 2)
            const mx = (x1 + x2) / 2 - (dy / len) * len * 0.08
            const my = (y1 + y2) / 2 + (dx / len) * len * 0.08
            return (
              <path
                key={i}
                d={`M${x1},${y1} Q${mx},${my} ${x2},${y2}`}
                fill="none"
                stroke={on ? "var(--foreground)" : "var(--muted-foreground)"}
                strokeOpacity={on ? 0.7 : focus ? 0.06 : 0.3}
                strokeWidth={
                  (0.8 + 3.2 * Math.sqrt(e.weight / maxW)) / Math.sqrt(view.k)
                }
                markerEnd={
                  focus && !on
                    ? undefined
                    : `url(#gm-arrow-${on ? "lit" : "dim"})`
                }
              />
            )
          })}
          {nodes.map((n) => {
            const isSel = n.id === selected
            const color =
              n.kind === "outside"
                ? "var(--muted-foreground)"
                : langColor(n.lang)
            return (
              <g
                key={n.id}
                data-node
                transform={`translate(${n.x},${n.y})`}
                className="cursor-pointer"
                opacity={lit(n.id) ? 1 : 0.2}
                onPointerEnter={() => setHover(n.id)}
                onPointerLeave={() => setHover((h) => (h === n.id ? null : h))}
                onPointerDown={(e) => {
                  e.stopPropagation()
                  const at = toGraph(e.clientX, e.clientY)
                  if (!at) return
                  const { gx, gy } = at
                  drag.current = {
                    kind: "node",
                    node: n,
                    dx: gx - n.x,
                    dy: gy - n.y,
                    moved: false,
                  }
                  svgRef.current?.setPointerCapture(e.pointerId)
                }}
                onDoubleClick={() => {
                  if (n.kind !== "file") onOpen(n.id)
                }}
              >
                {isSel && (
                  <circle
                    r={n.r + 5}
                    fill="none"
                    stroke="var(--foreground)"
                    strokeWidth={1.5}
                  />
                )}
                <circle
                  r={n.r}
                  fill={color}
                  fillOpacity={
                    n.kind === "file" ? 0.9 : n.kind === "outside" ? 0.06 : 0.22
                  }
                  stroke={color}
                  strokeWidth={n.kind === "file" ? 0 : 2}
                  strokeDasharray={n.kind === "outside" ? "4 3" : undefined}
                />
                {(labelled.has(n.id) ||
                  isSel ||
                  n.id === hover ||
                  (focus && near?.has(n.id))) && (
                  <text
                    y={n.r + 13}
                    textAnchor="middle"
                    className={cn(
                      "font-mono",
                      n.kind === "outside"
                        ? "fill-muted-foreground"
                        : "fill-foreground"
                    )}
                    fontSize={12 / Math.sqrt(view.k)}
                    style={{
                      paintOrder: "stroke",
                      stroke: "var(--background)",
                      strokeWidth: 3,
                    }}
                  >
                    {n.kind === "outside" ? `↗ ${n.label}` : n.label}
                  </text>
                )}
              </g>
            )
          })}
        </g>
      </svg>
      <div className="absolute right-3 bottom-3">
        <Button
          size="icon-sm"
          variant="outline"
          title="Fit to view"
          onClick={fit}
        >
          <MaximizeIcon />
        </Button>
      </div>
    </div>
  )
}

function LevelSummary({
  graph,
  onSelect,
}: {
  graph: ModuleGraph | null
  onSelect: (id: string) => void
}) {
  const top = graph ? [...graph.edges].slice(0, 12) : []
  const name = (id: string) =>
    graph
      ? labelOf(
          graph.nodes.find((n) => n.id === id)!,
          graph.dir
        )
      : id
  return (
    <div className="flex flex-col gap-4 p-4">
      <div>
        <div className="text-base font-semibold">Dependency graph</div>
        <p className="mt-1 text-sm text-muted-foreground">
          What depends on what, one folder at a time. An arrow from A to B means
          files in A import files in B. Only real imports count (Python,
          TypeScript and JavaScript imports, C# namespaces), not look-alike
          names. Double-click a folder to go inside; drag to move, scroll to
          zoom.
        </p>
      </div>
      {top.length > 0 && (
        <div className="flex flex-col gap-1.5">
          <div className="text-xs font-semibold tracking-wider text-muted-foreground uppercase">
            Strongest dependencies here
          </div>
          {top.map((e) => (
            <Pressable
              key={`${e.source}>${e.target}`}
              onClick={() => onSelect(e.source)}
              className="flex shrink-0 items-center gap-2 rounded-md px-2 py-1 text-left font-mono text-xs hover:bg-muted"
            >
              <span className="min-w-0 truncate">{name(e.source)}</span>
              <span className="shrink-0 text-muted-foreground">→</span>
              <span className="min-w-0 truncate">{name(e.target)}</span>
              <span className="ml-auto shrink-0 text-muted-foreground tabular-nums">
                {num(e.weight)}
              </span>
            </Pressable>
          ))}
          <p className="text-[11px] text-muted-foreground">
            Numbers are file-to-file imports.
          </p>
        </div>
      )}
    </div>
  )
}

function NodeDetails({
  node,
  graph,
  onSelect,
  onOpen,
}: {
  node: ModuleNode
  graph: ModuleGraph
  onSelect: (id: string) => void
  onOpen: (dir: string) => void
}) {
  const name = (id: string) =>
    labelOf(
      graph.nodes.find((n) => n.id === id)!,
      graph.dir
    )
  const uses = graph.edges
    .filter((e) => e.source === node.id)
    .map((e) => ({ id: e.target, w: e.weight }))
  const usedBy = graph.edges
    .filter((e) => e.target === node.id)
    .map((e) => ({ id: e.source, w: e.weight }))
  const Icon = node.kind === "file" ? FileCode2Icon : FolderIcon
  return (
    <div className="flex flex-col gap-4 p-4">
      <div className="flex items-start gap-3">
        <span className="flex size-9 shrink-0 items-center justify-center rounded-lg border bg-muted/50">
          <Icon className="size-4" />
        </span>
        <div className="min-w-0">
          <div className="font-mono text-sm font-semibold break-all">
            {node.id}
          </div>
          <div className="mt-0.5 flex items-center gap-1.5 text-xs text-muted-foreground">
            <span
              className="size-2 rounded-full"
              style={{ background: langColor(node.lang) }}
            />
            {langLabel(node.lang)} ·{" "}
            {node.kind === "file" ? "file" : `${num(node.files)} files`} ·{" "}
            {num(node.symbols)} symbols
          </div>
        </div>
      </div>
      {node.kind === "file" ? (
        <Button render={<Link to={fileHref(node.id)} />}>
          <FileCode2Icon /> Open file
        </Button>
      ) : (
        <Button onClick={() => onOpen(node.id)}>
          <FolderOpenIcon />{" "}
          {node.kind === "outside" ? "Go to this folder" : "Open folder"}
        </Button>
      )}
      <Neighbors
        title="Imports from"
        icon={ArrowUpRightIcon}
        items={uses}
        name={name}
        onSelect={onSelect}
      />
      <Neighbors
        title="Imported by"
        icon={ArrowDownLeftIcon}
        items={usedBy}
        name={name}
        onSelect={onSelect}
      />
      {node.kind !== "outside" &&
        (node.outside_uses > 0 || node.outside_used_by > 0) && (
          <p className="text-xs text-muted-foreground">
            Outside {graph.dir || "the repo root"}: imports{" "}
            {num(node.outside_uses)} files&apos; worth, imported{" "}
            {num(node.outside_used_by)} times.
          </p>
        )}
    </div>
  )
}

function Neighbors({
  title,
  icon: Icon,
  items,
  name,
  onSelect,
}: {
  title: string
  icon: typeof ArrowUpRightIcon
  items: { id: string; w: number }[]
  name: (id: string) => string
  onSelect: (id: string) => void
}) {
  const sorted = [...items].sort((a, b) => b.w - a.w)
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-1.5 text-xs font-semibold tracking-wider text-muted-foreground uppercase">
        <Icon className="size-3.5" /> {title}{" "}
        <span className="font-mono font-normal">{items.length}</span>
      </div>
      {sorted.length === 0 && (
        <span className="text-xs text-muted-foreground">
          Nothing at this level.
        </span>
      )}
      {sorted.map((n) => (
        <Pressable
          key={n.id}
          onClick={() => onSelect(n.id)}
          title={n.id}
          className="flex shrink-0 items-center gap-2 rounded-md px-2 py-1 text-left font-mono text-xs hover:bg-muted"
        >
          <span className="min-w-0 truncate">{name(n.id)}</span>
          <span className="ml-auto shrink-0 text-muted-foreground tabular-nums">
            {num(n.w)}
          </span>
        </Pressable>
      ))}
    </div>
  )
}
