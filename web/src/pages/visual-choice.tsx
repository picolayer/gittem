import { useEffect, useRef, useState, type MouseEvent } from "react"
import { Link, useLocation } from "react-router"
import {
  CheckIcon,
  ExternalLinkIcon,
  MessageSquarePlusIcon,
  MousePointerClickIcon,
  PenLineIcon,
  SplitIcon,
} from "lucide-react"

import { Avatar, Pill, Segmented } from "@/components/app/mock-ui"
import { Mono } from "@/components/app/page"
import { PreviewBadge, soon } from "@/components/app/preview"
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
  CHOICE_ROUTES,
  CHOICE_VARIANTS,
  DECIDERS,
  PINS,
  VOTES,
  type ChoiceRoute,
  type Pin,
  type VariantKey,
} from "@/mock/choices"
import { Pressable } from "@/components/ui/pressable"

const VIEWPORTS = ["desktop", "mobile"] as const
type Viewport = (typeof VIEWPORTS)[number]

const block = "bg-black/8 dark:bg-white/12"
const soft = "bg-black/[0.04] dark:bg-white/6"
const ink = "bg-black/70 dark:bg-white/40"

/** A wireframe "screenshot" of one variant, drawn with plain blocks. */
export function VariantWireframe({
  variant,
  route,
  viewport,
  className,
}: {
  variant: VariantKey
  route: ChoiceRoute
  viewport: Viewport
  className?: string
}) {
  const mobile = viewport === "mobile"
  const refund = route === "/orders/:id/refund"
  const rows = refund ? 3 : 4
  const side = !mobile && (variant === "B" || (refund && variant === "A"))
  return (
    <div
      className={cn(
        "relative flex flex-col overflow-hidden rounded-md border bg-card",
        mobile ? "mx-auto aspect-[9/16] w-[58%]" : "aspect-[16/10] w-full",
        className
      )}
    >
      <div
        className={cn(
          "flex h-[9%] shrink-0 items-center gap-1.5 px-[5%]",
          soft
        )}
      >
        <span className={cn("h-1/3 w-[16%] rounded-sm", block)} />
        {!mobile && (
          <span className={cn("ml-auto h-1/4 w-[10%] rounded-sm", block)} />
        )}
      </div>
      <div
        className={cn(
          "flex min-h-0 flex-1 gap-[4%] p-[5%]",
          mobile && "flex-col"
        )}
      >
        <div className="flex min-w-0 flex-1 flex-col gap-[5%]">
          <span className={cn("h-[8%] w-[45%] shrink-0 rounded-sm", block)} />
          {variant === "C" && refund && (
            <div className="flex h-[8%] shrink-0 items-center gap-[4%]">
              {[0, 1, 2].map((i) => (
                <div key={i} className="flex flex-1 items-center gap-[6%]">
                  <span
                    className={cn(
                      "aspect-square h-full rounded-full",
                      i === 0 ? ink : block
                    )}
                  />
                  <span className={cn("h-[40%] flex-1 rounded-sm", soft)} />
                </div>
              ))}
            </div>
          )}
          {Array.from({ length: rows }, (_, i) => (
            <div key={i} className="flex h-[9%] shrink-0 items-center gap-[3%]">
              {variant === "A" && (
                <span
                  className={cn(
                    "aspect-square h-[70%] rounded-[2px] border border-current opacity-60",
                    i < 2 && "bg-current/40"
                  )}
                />
              )}
              <span className={cn("h-[60%] w-[45%] rounded-sm", soft)} />
              <span
                className={cn("ml-auto h-[60%] w-[16%] rounded-sm", block)}
              />
            </div>
          ))}
          {variant === "C" && !refund && (
            <span
              className={cn("mt-auto h-[10%] w-[34%] shrink-0 rounded-sm", ink)}
            />
          )}
          {variant === "C" && refund && (
            <div className="mt-auto flex h-[10%] shrink-0 gap-[3%]">
              <span className={cn("w-[22%] rounded-sm", block)} />
              <span className={cn("ml-auto w-[26%] rounded-sm", ink)} />
            </div>
          )}
          {variant === "A" && !side && (
            <span
              className={cn("mt-auto h-[10%] w-[40%] shrink-0 rounded-sm", ink)}
            />
          )}
        </div>
        {(side || (mobile && variant === "B")) && (
          <div
            className={cn(
              "flex flex-col gap-[6%] rounded-md p-[4%]",
              soft,
              mobile ? "h-[34%]" : "w-[36%]"
            )}
          >
            <span className={cn("h-[9%] w-[60%] shrink-0 rounded-sm", block)} />
            {variant === "B" ? (
              <>
                <div className="relative flex h-[10%] shrink-0 items-center">
                  <span className={cn("h-[25%] w-full rounded-full", block)} />
                  <span
                    className={cn(
                      "absolute left-0 h-[25%] w-[62%] rounded-full",
                      ink
                    )}
                  />
                  <span className="absolute left-[60%] aspect-square h-full rounded-full border border-black/40 bg-white dark:border-white/40 dark:bg-black" />
                </div>
                <span
                  className={cn(
                    "h-[22%] w-full shrink-0 rounded-sm border border-dashed border-black/15 dark:border-white/20"
                  )}
                />
              </>
            ) : (
              <>
                <span
                  className={cn("h-[8%] w-[80%] shrink-0 rounded-sm", block)}
                />
                <span className="h-[8%] w-[50%] shrink-0 rounded-sm bg-success/40" />
              </>
            )}
            <span
              className={cn("mt-auto h-[14%] w-full shrink-0 rounded-sm", ink)}
            />
          </div>
        )}
      </div>
    </div>
  )
}

function PinDot({
  n,
  active,
  x,
  y,
}: {
  n: number
  active?: boolean
  x: number
  y: number
}) {
  return (
    <span
      className={cn(
        "pointer-events-none absolute flex size-5 -translate-x-1/2 -translate-y-full items-center justify-center rounded-full rounded-bl-none border-2 border-background font-mono text-[10px] font-semibold shadow-sm",
        active ? "bg-warning text-black" : "bg-foreground text-background"
      )}
      style={{ left: `${x}%`, top: `${y}%` }}
    >
      {n}
    </span>
  )
}

export function VisualChoice() {
  const [route, setRoute] = useState<ChoiceRoute>(CHOICE_ROUTES[0])
  const [viewport, setViewport] = useState<Viewport>("desktop")
  const [mine, setMine] = useState<VariantKey | null>(null)
  const [commenting, setCommenting] = useState(false)
  const [pins, setPins] = useState<Pin[]>(PINS)
  const [draft, setDraft] = useState<{ id: string; text: string } | null>(null)
  const [changes, setChanges] = useState<VariantKey[]>([])
  const [recorded, setRecorded] = useState(false)
  const ref = useRef<HTMLDivElement>(null)
  const { hash } = useLocation()

  useEffect(() => {
    if (hash === "#choose") ref.current?.scrollIntoView({ block: "start" })
  }, [hash])

  const visiblePins = pins.filter((p) => p.route === route)
  const votes = [
    ...VOTES,
    ...(mine
      ? [{ who: "you", role: "product", variant: mine, at: "now" }]
      : []),
  ]
  const tally = (k: VariantKey) => votes.filter((v) => v.variant === k).length

  const addPin = (variant: VariantKey, e: MouseEvent<HTMLDivElement>) => {
    if (!commenting) return
    const r = e.currentTarget.getBoundingClientRect()
    const id = `new-${pins.length + 1}`
    const x = Math.round(((e.clientX - r.left) / r.width) * 100)
    const y = Math.round(((e.clientY - r.top) / r.height) * 100)
    setPins((p) => [...p, { id, variant, route, x, y, who: "you", text: "" }])
    setDraft({ id, text: "" })
    setCommenting(false)
  }
  const saveDraft = () => {
    if (!draft) return
    const text = draft.text.trim()
    setPins((p) =>
      text
        ? p.map((x) => (x.id === draft.id ? { ...x, text } : x))
        : p.filter((x) => x.id !== draft.id)
    )
    setDraft(null)
  }

  return (
    <Card ref={ref} id="choose" className="scroll-mt-4">
      <CardHeader>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <CardTitle className="flex items-center gap-2">
            <SplitIcon className="size-4 text-muted-foreground" /> Choose a
            variant <PreviewBadge />
          </CardTitle>
          {recorded ? (
            <Pill className="border-success/30 bg-success/10 text-success">
              decision recorded
            </Pill>
          ) : (
            <Pill className="border-warning/30 bg-warning/10 text-warning">
              needs a choice
            </Pill>
          )}
        </div>
        <CardDescription>
          Three variants, each live on masked prod data. Compare them per route
          and viewport, pin comments on the screenshot, and pick one. The
          decision is recorded on the intent and the agent builds on the chosen
          variant.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          {CHOICE_ROUTES.map((r) => (
            <Pressable
              key={r}
              onClick={() => setRoute(r)}
              className={cn(
                "rounded-md border px-2 py-1 font-mono text-xs transition-colors hover:bg-muted",
                r === route && "border-foreground/25 bg-muted"
              )}
            >
              {r}
            </Pressable>
          ))}
          <div className="ml-auto flex items-center gap-2">
            <Button
              size="sm"
              variant={commenting ? "default" : "outline"}
              onClick={() => setCommenting((c) => !c)}
            >
              <MessageSquarePlusIcon />{" "}
              {commenting ? "Click a screenshot…" : "Comment"}
            </Button>
            <Segmented
              value={viewport}
              options={VIEWPORTS}
              onChange={setViewport}
            />
          </div>
        </div>

        <div className="grid gap-3 md:grid-cols-3">
          {CHOICE_VARIANTS.map((v) => {
            const chosen = mine === v.key
            const vPins = visiblePins.filter((p) => p.variant === v.key)
            return (
              <div
                key={v.key}
                className={cn(
                  "flex flex-col gap-2 rounded-xl border p-2.5 transition-colors",
                  chosen && "border-foreground/40 ring-1 ring-foreground/15"
                )}
              >
                <div className="flex items-center gap-2 text-sm">
                  <span
                    className={cn(
                      "flex size-5 items-center justify-center rounded-md font-mono text-[11px] font-semibold",
                      chosen ? "bg-foreground text-background" : "bg-muted"
                    )}
                  >
                    {v.key}
                  </span>
                  <span className="truncate font-medium">{v.title}</span>
                  <span className="ml-auto font-mono text-[11px] whitespace-nowrap text-muted-foreground tabular-nums">
                    {tally(v.key)} votes
                  </span>
                </div>
                <div
                  className={cn(
                    "gm-grid-bg relative rounded-lg border bg-muted/30 p-2",
                    commenting && "cursor-crosshair ring-1 ring-warning/50"
                  )}
                  onClick={(e) => addPin(v.key, e)}
                >
                  <VariantWireframe
                    variant={v.key}
                    route={route}
                    viewport={viewport}
                  />
                  {vPins.map((p) => (
                    <PinDot
                      key={p.id}
                      n={pins.indexOf(p) + 1}
                      x={p.x}
                      y={p.y}
                      active={draft?.id === p.id}
                    />
                  ))}
                </div>
                <div className="min-h-8 text-xs text-muted-foreground">
                  {v.note}
                </div>
                {changes.includes(v.key) && (
                  <div className="text-[11px] text-warning">
                    Changes requested · agent is revising this variant
                  </div>
                )}
                <div className="flex items-center gap-1.5">
                  <Button
                    size="sm"
                    className="flex-1"
                    variant={chosen ? "default" : "outline"}
                    disabled={recorded}
                    onClick={() => setMine(chosen ? null : v.key)}
                  >
                    {chosen && <CheckIcon />}{" "}
                    {chosen ? `Chose ${v.key}` : `Choose ${v.key}`}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    title="Request changes"
                    disabled={recorded}
                    onClick={() =>
                      setChanges((c) =>
                        c.includes(v.key)
                          ? c.filter((x) => x !== v.key)
                          : [...c, v.key]
                      )
                    }
                  >
                    <PenLineIcon />
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    title={v.preview}
                    onClick={() => soon("Live variant previews")}
                  >
                    <ExternalLinkIcon />
                  </Button>
                </div>
              </div>
            )
          })}
        </div>

        <div className="grid gap-3 lg:grid-cols-2">
          <div className="flex flex-col gap-1.5 rounded-lg border p-3">
            <div className="text-[11px] font-medium text-muted-foreground">
              Comments on {route} · {visiblePins.length}
            </div>
            {visiblePins.length === 0 && (
              <div className="text-xs text-muted-foreground">
                No comments on this route yet.
              </div>
            )}
            {visiblePins.map((p) => (
              <div key={p.id} className="flex items-start gap-2 text-xs">
                <span className="mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full bg-foreground font-mono text-[9px] text-background">
                  {pins.indexOf(p) + 1}
                </span>
                <div className="min-w-0 flex-1">
                  <span className="font-medium">{p.who}</span>{" "}
                  <span className="text-muted-foreground">on {p.variant}</span>
                  {draft?.id === p.id ? (
                    <form
                      className="mt-1 flex gap-1.5"
                      onSubmit={(e) => {
                        e.preventDefault()
                        saveDraft()
                      }}
                    >
                      <input
                        autoFocus
                        value={draft.text}
                        onChange={(e) =>
                          setDraft({ id: p.id, text: e.target.value })
                        }
                        onBlur={saveDraft}
                        placeholder="Write a comment, Enter to pin it"
                        className="h-7 min-w-0 flex-1 rounded-md border bg-transparent px-2 text-xs outline-none focus:border-foreground/30"
                      />
                    </form>
                  ) : (
                    <div className="text-foreground/85">{p.text}</div>
                  )}
                </div>
              </div>
            ))}
            {!commenting && !draft && (
              <div className="mt-1 flex items-center gap-1.5 text-[11px] text-muted-foreground">
                <MousePointerClickIcon className="size-3" /> Comment, then click
                a screenshot to pin a note to that spot.
              </div>
            )}
          </div>

          <div className="flex flex-col gap-2 rounded-lg border p-3">
            <div className="text-[11px] font-medium text-muted-foreground">
              Who chose what
            </div>
            {votes.map((v) => (
              <div key={v.who} className="flex items-center gap-2 text-xs">
                <Avatar name={v.who} className="size-5 text-[9px]" />
                <span className="font-medium">{v.who}</span>
                <span className="text-muted-foreground">{v.role}</span>
                {"required" in v && v.required && <Pill>decider</Pill>}
                <span className="ml-auto flex items-center gap-2">
                  <Mono className="text-muted-foreground">{v.at}</Mono>
                  <span className="flex size-5 items-center justify-center rounded-md bg-muted font-mono text-[11px] font-semibold">
                    {v.variant}
                  </span>
                </span>
              </div>
            ))}
            <div className="mt-auto border-t pt-2 text-xs">
              {recorded && mine ? (
                <div className="flex flex-col gap-0.5">
                  <span>
                    <span className="font-medium">Decision on INT-142:</span>{" "}
                    variant {mine} (
                    {CHOICE_VARIANTS.find((v) => v.key === mine)?.title}).
                  </span>
                  <span className="text-muted-foreground">
                    Recorded in the intent and the event log with {votes.length}{" "}
                    votes and {pins.filter((p) => p.text).length} comments.
                    Variants{" "}
                    {CHOICE_VARIANTS.filter((v) => v.key !== mine)
                      .map((v) => v.key)
                      .join(" and ")}{" "}
                    previews are torn down.
                  </span>
                </div>
              ) : (
                <div className="flex flex-wrap items-center gap-2">
                  <span className="min-w-0 flex-1 text-muted-foreground">
                    Deciders: {DECIDERS.join(", ")}. Agents pause the UI stack
                    until one is chosen.
                  </span>
                  <Button
                    size="sm"
                    disabled={!mine}
                    onClick={() => setRecorded(true)}
                  >
                    {mine
                      ? `Record decision · ${mine}`
                      : "Choose a variant first"}
                  </Button>
                </div>
              )}
            </div>
          </div>
        </div>
      </CardContent>
    </Card>
  )
}

/** Compact card for the Inbox: variants waiting for a product decision. */
export function NeedsChoice() {
  return (
    <Card size="sm">
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <SplitIcon className="size-4 text-muted-foreground" /> Needs your
          choice
        </CardTitle>
        <CardDescription>
          <Mono>INT-142</Mono> · Partial refunds: 3 refund UI variants, 3 votes
          so far
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-2.5">
        <Link
          to="/intents/INT-142#choose"
          className="grid grid-cols-3 gap-1.5 rounded-lg transition-opacity hover:opacity-80"
        >
          {CHOICE_VARIANTS.map((v) => (
            <div key={v.key} className="flex flex-col gap-1">
              <VariantWireframe
                variant={v.key}
                route={CHOICE_ROUTES[0]}
                viewport="desktop"
              />
              <span className="text-center font-mono text-[10px] text-muted-foreground">
                {v.key}
              </span>
            </div>
          ))}
        </Link>
        <Button
          size="sm"
          variant="outline"
          render={<Link to="/intents/INT-142#choose" />}
        >
          Compare and choose
        </Button>
      </CardContent>
    </Card>
  )
}
