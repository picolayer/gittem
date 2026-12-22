import {
  CheckCircle2Icon,
  CircleDashedIcon,
  Loader2Icon,
  MinusCircleIcon,
  XCircleIcon,
} from "lucide-react"

import type { CheckStatus, Risk } from "@/mock/intents"
import { cn } from "@/lib/utils"
import { Pressable } from "@/components/ui/pressable"

export function CheckIcon({
  status,
  className,
}: {
  status: CheckStatus
  className?: string
}) {
  const m = {
    pass: [CheckCircle2Icon, "text-success"],
    fail: [XCircleIcon, "text-destructive"],
    running: [Loader2Icon, "text-foreground animate-spin"],
    pending: [CircleDashedIcon, "text-muted-foreground"],
    waived: [MinusCircleIcon, "text-muted-foreground"],
  } as const
  const [Icon, cls] = m[status]
  return <Icon className={cn("size-4 shrink-0", cls, className)} />
}

export function RiskBadge({ risk, zone }: { risk: Risk; zone?: string }) {
  const cls = {
    low: "border-success/30 bg-success/10 text-success",
    medium: "border-warning/30 bg-warning/10 text-warning",
    high: "border-destructive/30 bg-destructive/10 text-destructive",
  }[risk]
  return (
    <span
      className={cn(
        "inline-flex h-5 items-center gap-1 rounded-full border px-2 text-[11px] font-medium whitespace-nowrap",
        cls
      )}
    >
      {risk} risk{zone && <span className="opacity-75">· {zone}</span>}
    </span>
  )
}

export function Avatar({
  name,
  agent,
  className,
}: {
  name: string
  agent?: boolean
  className?: string
}) {
  const initials = name
    .split(/[-\s]/)
    .map((p) => p[0])
    .join("")
    .slice(0, 2)
    .toUpperCase()
  return (
    <span
      title={name}
      className={cn(
        "inline-flex size-6 shrink-0 items-center justify-center rounded-full text-[10px] font-semibold",
        agent
          ? "rounded-md bg-foreground/10 text-foreground"
          : "bg-muted text-foreground",
        className
      )}
    >
      {initials}
    </span>
  )
}

export function Pill({
  children,
  className,
}: {
  children: React.ReactNode
  className?: string
}) {
  return (
    <span
      className={cn(
        "inline-flex h-5 items-center rounded-full border bg-muted/40 px-2 text-[11px] font-medium whitespace-nowrap text-muted-foreground",
        className
      )}
    >
      {children}
    </span>
  )
}

/** Compact segmented toggle used for scopes, environments and view modes in preview pages. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  className,
  render,
}: {
  value: T
  options: readonly T[]
  onChange: (v: T) => void
  className?: string
  render?: (v: T) => React.ReactNode
}) {
  return (
    <div
      role="group"
      className={cn(
        "inline-flex h-7 items-center rounded-lg bg-muted p-[3px] text-xs",
        className
      )}
    >
      {options.map((o) => (
        <Pressable
          key={o}
          aria-pressed={o === value}
          onClick={() => onChange(o)}
          className={cn(
            "flex h-full items-center gap-1 rounded-md px-2.5 font-medium whitespace-nowrap text-muted-foreground transition-colors hover:text-foreground",
            o === value && "bg-background text-foreground shadow-xs"
          )}
        >
          {render ? render(o) : o}
        </Pressable>
      ))}
    </div>
  )
}
