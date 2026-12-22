import { useState } from "react"
import {
  ChevronDownIcon,
  ChevronRightIcon,
  ExternalLinkIcon,
  EyeIcon,
  FileDiffIcon,
} from "lucide-react"

import { Pill, Segmented } from "@/components/app/mock-ui"
import { Mono } from "@/components/app/page"
import { PreviewBadge, SoonButton } from "@/components/app/preview"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { cn } from "@/lib/utils"
import {
  SCHEMES,
  SEMANTIC_DIFF,
  VIEWPORTS,
  VISUAL_ROUTES,
  type SemanticChange,
} from "@/mock/review"
import { Pressable } from "@/components/ui/pressable"

type Viewport = (typeof VIEWPORTS)[number]
type Scheme = (typeof SCHEMES)[number]
type Route = (typeof VISUAL_ROUTES)[number]

/** A wireframe "screenshot" drawn with plain blocks. `after` adds the changed content inside the region. */
function Wireframe({
  route,
  after,
  viewport,
  scheme,
}: {
  route: Route
  after: boolean
  viewport: Viewport
  scheme: Scheme
}) {
  const dark = scheme === "dark"
  const block = dark ? "bg-white/12" : "bg-black/8"
  const soft = dark ? "bg-white/6" : "bg-black/[0.04]"
  const mobile = viewport === "mobile"
  const r = route.region
  const checkout = route.route === "/checkout"
  return (
    <div
      className={cn(
        "relative mx-auto overflow-hidden rounded-lg border",
        dark ? "dark bg-card text-card-foreground" : "bg-white",
        mobile ? "aspect-[9/16] w-[46%]" : "aspect-[16/10] w-full"
      )}
    >
      <div className={cn("flex h-[9%] items-center gap-1.5 px-[5%]", soft)}>
        <span className={cn("h-1/3 w-[14%] rounded-sm", block)} />
        {!mobile && (
          <>
            <span className={cn("ml-auto h-1/4 w-[8%] rounded-sm", block)} />
            <span className={cn("h-1/4 w-[8%] rounded-sm", block)} />
          </>
        )}
      </div>
      <div
        className="absolute top-[15%] left-[6%] flex flex-col gap-[3%]"
        style={{ height: "35%", right: checkout ? "46%" : "6%" }}
      >
        <span className={cn("h-[16%] w-[45%] rounded-sm", block)} />
        <span className={cn("h-[9%] w-[70%] rounded-sm", soft)} />
        <span className={cn("h-[9%] w-[60%] rounded-sm", soft)} />
      </div>
      <div
        className="absolute left-[6%] flex flex-col gap-[4%]"
        style={{ top: "58%", height: "30%", right: checkout ? "46%" : "6%" }}
      >
        {[0, 1, 2].map((i) => (
          <div key={i} className="flex h-[28%] items-center gap-[3%]">
            {after && r && route.route === "/orders/:id" && (
              <span className="aspect-square h-[55%] rounded-[2px] border border-current opacity-60" />
            )}
            <span className={cn("h-[55%] w-[40%] rounded-sm", soft)} />
            <span className={cn("ml-auto h-[55%] w-[14%] rounded-sm", block)} />
            {after && r && route.route === "/orders/:id" && i === 0 && (
              <span className="h-[55%] w-[12%] rounded-full bg-success/40" />
            )}
          </div>
        ))}
      </div>
      {r && checkout && (
        <div
          className={cn(
            "absolute flex flex-col justify-center gap-[8%] rounded-md px-[3%]",
            soft
          )}
          style={{
            left: `${r.x}%`,
            top: `${r.y}%`,
            width: `${r.w}%`,
            height: `${r.h}%`,
          }}
        >
          <span className={cn("h-[14%] w-[70%] rounded-sm", block)} />
          {after && (
            <span className="h-[14%] w-[55%] rounded-sm bg-success/40" />
          )}
          <span
            className={cn(
              "h-[18%] w-full rounded-sm",
              dark ? "bg-white/30" : "bg-black/70"
            )}
          />
        </div>
      )}
      {after && r && (
        <span
          className="pointer-events-none absolute rounded-sm border-2 border-dashed border-warning bg-warning/10"
          style={{
            left: `${r.x - 1}%`,
            top: `${r.y - 2}%`,
            width: `${r.w + 2}%`,
            height: `${r.h + 4}%`,
          }}
        />
      )}
    </div>
  )
}

export function VisualChanges() {
  const [viewport, setViewport] = useState<Viewport>("desktop")
  const [scheme, setScheme] = useState<Scheme>("light")
  const [routeIdx, setRouteIdx] = useState(0)
  const route = VISUAL_ROUTES[routeIdx]

  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <EyeIcon className="size-4 text-muted-foreground" /> Visual changes{" "}
          <PreviewBadge />
        </CardTitle>
        <CardDescription>
          Affected routes picked from the code graph, captured in the ephemeral
          environment and compared with main.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          {VISUAL_ROUTES.map((r, i) => (
            <Pressable
              key={r.route}
              onClick={() => setRouteIdx(i)}
              className={cn(
                "flex items-center gap-1.5 rounded-md border px-2 py-1 font-mono text-xs transition-colors hover:bg-muted",
                i === routeIdx && "border-foreground/25 bg-muted"
              )}
            >
              <span
                className={cn(
                  "size-1.5 rounded-full",
                  r.change === "changed"
                    ? "bg-warning"
                    : "bg-muted-foreground/40"
                )}
              />
              {r.route}
              <span className="text-muted-foreground">{r.diff}</span>
            </Pressable>
          ))}
          <div className="ml-auto flex gap-2">
            <Segmented
              value={viewport}
              options={VIEWPORTS}
              onChange={setViewport}
            />
            <Segmented value={scheme} options={SCHEMES} onChange={setScheme} />
          </div>
        </div>
        <div className="grid gap-3 md:grid-cols-2">
          {(["before", "after"] as const).map((side) => (
            <div key={side} className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between text-[11px] text-muted-foreground">
                <span className="font-medium text-foreground">
                  {side === "before" ? "main" : "INT-142 · variant A"}
                </span>
                <span>
                  {viewport} · {scheme}
                </span>
              </div>
              <div className="gm-grid-bg rounded-lg border bg-muted/30 p-3">
                <Wireframe
                  route={route}
                  after={side === "after"}
                  viewport={viewport}
                  scheme={scheme}
                />
              </div>
            </div>
          ))}
        </div>
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span
            className={cn(
              "min-w-0 flex-1",
              route.change === "changed"
                ? "text-foreground"
                : "text-muted-foreground"
            )}
          >
            {route.change === "changed" && (
              <span className="mr-1.5 inline-block size-2 rounded-sm border border-dashed border-warning" />
            )}
            {route.note}
          </span>
          <SoonButton size="sm" feature="Overlay and slider visual diffs">
            Overlay
          </SoonButton>
          <SoonButton size="sm" feature="Live route previews">
            <ExternalLinkIcon /> Open live preview
          </SoonButton>
        </div>
      </CardContent>
    </Card>
  )
}

const KIND_CLS: Record<SemanticChange["kind"], string> = {
  modified: "text-foreground",
  added: "text-success",
  moved: "text-muted-foreground",
  renamed: "text-muted-foreground",
  generated: "text-muted-foreground",
  lockfile: "text-muted-foreground",
}

function ChangeRow({ c }: { c: SemanticChange }) {
  const [open, setOpen] = useState(c.kind === "modified" && Boolean(c.lines))
  const collapsible = Boolean(c.lines)
  return (
    <div className="border-b last:border-0">
      <Pressable
        onClick={() => collapsible && setOpen((o) => !o)}
        className={cn(
          "flex w-full items-center gap-2.5 px-4 py-2 text-left",
          collapsible && "hover:bg-muted/40"
        )}
      >
        {collapsible ? (
          open ? (
            <ChevronDownIcon className="size-3.5 shrink-0 text-muted-foreground" />
          ) : (
            <ChevronRightIcon className="size-3.5 shrink-0 text-muted-foreground" />
          )
        ) : (
          <span className="size-3.5 shrink-0" />
        )}
        <span
          className={cn(
            "w-16 shrink-0 text-[11px] font-medium",
            KIND_CLS[c.kind]
          )}
        >
          {c.kind}
        </span>
        <Mono className="shrink-0 text-[13px] font-medium">{c.symbol}</Mono>
        <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
          {c.summary}
        </span>
        {c.risk && (
          <span
            className={cn(
              "text-[11px]",
              c.risk === "high"
                ? "text-destructive"
                : c.risk === "medium"
                  ? "text-warning"
                  : "text-muted-foreground"
            )}
          >
            {c.risk}
          </span>
        )}
      </Pressable>
      {open && c.lines && (
        <div className="mx-4 mb-2.5 overflow-hidden rounded-md border">
          <div className="border-b bg-muted/40 px-3 py-1 font-mono text-[11px] text-muted-foreground">
            {c.path}
          </div>
          {c.lines.map((l, i) => (
            <div
              key={i}
              className={cn(
                "flex gap-2 px-3 font-mono text-[11.5px] leading-6 whitespace-pre",
                l.t === "+" && "bg-success/10",
                l.t === "-" && "bg-destructive/10 text-muted-foreground"
              )}
            >
              <span className="w-3 shrink-0 text-muted-foreground select-none">
                {l.t}
              </span>
              <span className="min-w-0 truncate">{l.s}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

const LINE_FILES = [
  { path: "crates/orders/src/service.rs", add: 64, del: 12 },
  { path: "crates/orders/src/tax.rs", add: 48, del: 0 },
  { path: "crates/orders/src/pricing.rs", add: 0, del: 48 },
  { path: "crates/orders/src/model.rs", add: 22, del: 3 },
  { path: "crates/orders/src/refund.rs", add: 31, del: 0 },
  { path: "crates/db/src/models.rs", add: 19, del: 19 },
  { path: "crates/api/src/routes/refunds.rs", add: 58, del: 14 },
  { path: "admin/src/db/schema.ts", add: 212, del: 180 },
  { path: "Cargo.lock", add: 6, del: 6 },
]

export function SemanticDiff() {
  const [mode, setMode] = useState<"Semantic" | "Lines">("Semantic")
  const main = SEMANTIC_DIFF.filter(
    (c) => c.kind === "modified" || c.kind === "added"
  )
  const moved = SEMANTIC_DIFF.filter(
    (c) => c.kind === "moved" || c.kind === "renamed"
  )
  const noise = SEMANTIC_DIFF.filter(
    (c) => c.kind === "generated" || c.kind === "lockfile"
  )
  const [showCollapsed, setShowCollapsed] = useState(false)

  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <CardTitle className="flex items-center gap-2">
            <FileDiffIcon className="size-4 text-muted-foreground" /> Changes{" "}
            <PreviewBadge />
          </CardTitle>
          <Segmented
            value={mode}
            options={["Semantic", "Lines"] as const}
            onChange={setMode}
          />
        </div>
        <CardDescription>
          Grouped by symbol, ordered by risk. Moves, renames, generated files
          and lockfiles are collapsed.
        </CardDescription>
      </CardHeader>
      {mode === "Semantic" ? (
        <CardContent className="flex flex-col gap-2 px-0">
          <div className="border-y">
            {main.map((c) => (
              <ChangeRow key={c.symbol} c={c} />
            ))}
          </div>
          <Pressable
            onClick={() => setShowCollapsed((s) => !s)}
            className="mx-4 flex items-center gap-2 rounded-md border border-dashed px-3 py-1.5 text-left text-xs text-muted-foreground hover:bg-muted/40"
          >
            {showCollapsed ? (
              <ChevronDownIcon className="size-3.5" />
            ) : (
              <ChevronRightIcon className="size-3.5" />
            )}
            {moved.length} moved or renamed · {noise.length} generated or
            lockfile changes, collapsed
            <Pill className="ml-auto">no logic change</Pill>
          </Pressable>
          {showCollapsed && (
            <div className="border-y">
              {[...moved, ...noise].map((c) => (
                <ChangeRow key={c.symbol} c={c} />
              ))}
            </div>
          )}
        </CardContent>
      ) : (
        <CardContent className="flex flex-col divide-y px-0">
          {LINE_FILES.map((f) => (
            <div
              key={f.path}
              className="flex items-center gap-3 px-4 py-1.5 text-xs"
            >
              <Mono className="min-w-0 flex-1 truncate">{f.path}</Mono>
              <span className="font-mono text-success tabular-nums">
                +{f.add}
              </span>
              <span className="w-10 font-mono text-destructive tabular-nums">
                −{f.del}
              </span>
            </div>
          ))}
          <div className="px-4 pt-2 text-[11px] text-muted-foreground">
            {LINE_FILES.reduce((a, f) => a + f.add + f.del, 0)} changed lines
            across {LINE_FILES.length} files. The semantic view shows the same
            change as {main.length} symbol changes.
          </div>
        </CardContent>
      )}
    </Card>
  )
}
