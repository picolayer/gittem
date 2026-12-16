import {
  createContext,
  useCallback,
  useContext,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react"
import { createPortal } from "react-dom"

import { cn } from "@/lib/utils"

/**
 * Inset panel layout. The window background is the frame; the main panel (top bar + page) and any
 * side panels a page opens sit next to each other on it, separated by a gap.
 *
 * Pages open a side panel with <SidePanel>. On wide screens it is portalled into a sibling panel slot
 * left or right of the main panel; on narrow screens it renders inline in the page instead.
 */

type Slots = { left: HTMLElement | null; right: HTMLElement | null }
const SlotsContext = createContext<Slots>({ left: null, right: null })

export function PanelGroup({
  children,
  className,
}: {
  children: ReactNode
  className?: string
}) {
  const [left, setLeft] = useState<HTMLDivElement | null>(null)
  const [right, setRight] = useState<HTMLDivElement | null>(null)
  return (
    <SlotsContext.Provider value={{ left, right }}>
      <div className={cn("flex min-h-0 min-w-0 flex-1 gap-2", className)}>
        <div ref={setLeft} className="contents" />
        {children}
        <div ref={setRight} className="contents" />
      </div>
    </SlotsContext.Provider>
  )
}

export function Panel({
  children,
  className,
  ...props
}: React.ComponentProps<"section">) {
  return (
    <section data-panel className={cn("gm-panel", className)} {...props}>
      {children}
    </section>
  )
}

const FLAT =
  "*:data-[slot=card]:rounded-none *:data-[slot=card]:bg-transparent *:data-[slot=card]:ring-0 " +
  "*:data-[slot=empty-state]:min-h-full *:data-[slot=empty-state]:rounded-none *:data-[slot=empty-state]:border-0"

function subscribe(query: string) {
  return (cb: () => void) => {
    const mql = window.matchMedia(query)
    mql.addEventListener("change", cb)
    return () => mql.removeEventListener("change", cb)
  }
}

export function useMediaQuery(query: string) {
  const sub = useCallback((cb: () => void) => subscribe(query)(cb), [query])
  return useSyncExternalStore(
    sub,
    () => window.matchMedia(query).matches,
    () => false
  )
}

export function SidePanel({
  side = "right",
  minWidth = 1280,
  className,
  inlineClassName,
  flat,
  children,
}: {
  side?: "left" | "right"
  /** Viewport width from which the panel is detached from the page. */
  minWidth?: number
  /** Classes for the detached panel (width etc.). */
  className?: string
  /** Classes for the inline fallback wrapper on narrow screens. */
  inlineClassName?: string
  /** Scroll the content and drop the chrome of top-level cards/empty states (the panel is the surface). */
  flat?: boolean
  children: ReactNode
}) {
  const slots = useContext(SlotsContext)
  const wide = useMediaQuery(`(min-width: ${minWidth}px)`)
  const target = slots[side]
  if (wide && target) {
    return createPortal(
      <Panel className={cn("shrink-0", className)}>
        {flat ? (
          <div className={cn("gm-scroll min-h-0 flex-1 overflow-auto", FLAT)}>
            {children}
          </div>
        ) : (
          children
        )}
      </Panel>,
      target
    )
  }
  return <div className={inlineClassName}>{children}</div>
}

/** Small uppercase header row used at the top of side panels and lists. */
export function PanelHeader({
  children,
  right,
  className,
}: {
  children: ReactNode
  right?: ReactNode
  className?: string
}) {
  return (
    <div
      className={cn(
        "flex h-11 shrink-0 items-center justify-between gap-2 px-4 text-[13px] font-medium",
        className
      )}
    >
      <div className="flex min-w-0 items-center gap-2">{children}</div>
      {right}
    </div>
  )
}
