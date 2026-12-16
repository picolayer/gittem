import type { ComponentProps, ReactNode } from "react"
import { SparklesIcon } from "lucide-react"
import { toast } from "sonner"
import { cn } from "@/lib/utils"
import { useShowPreviews } from "@/lib/prefs"

import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"

export type Stage = 1 | 2 | 3

const STAGE_LABEL: Record<Stage, string> = {
  1: "Stage 1 · local across your machines",
  2: "Stage 2 · team hub next to GitHub",
  3: "Stage 3 · gittem cloud",
}

export function soon(feature: string, stage: Stage = 2) {
  toast(`${feature} is on the roadmap`, {
    description: `${STAGE_LABEL[stage]}. This control is a preview in the demo.`,
    icon: <SparklesIcon className="size-4 text-muted-foreground" />,
  })
}

export function PreviewBadge({
  className,
  label = "Preview",
}: {
  className?: string
  label?: string
}) {
  return (
    <Badge
      variant="outline"
      className={cn(
        "border-border bg-transparent text-[10px] font-medium tracking-wide text-muted-foreground uppercase",
        className
      )}
    >
      {label}
    </Badge>
  )
}

/**
 * A button for something on the roadmap: it says so when clicked. Hidden unless previews are
 * on (Settings → Show previews), so real pages only show controls that work.
 */
export function SoonButton({
  feature,
  stage = 2,
  children,
  ...props
}: ComponentProps<typeof Button> & { feature: string; stage?: Stage }) {
  const show = useShowPreviews()
  if (!show) return null
  return (
    <Button
      variant="outline"
      {...props}
      onClick={(e) => {
        e.preventDefault()
        soon(feature, stage)
      }}
    >
      {children}
    </Button>
  )
}

export function PreviewBanner({
  stage = 2,
  children,
}: {
  stage?: Stage
  children: ReactNode
}) {
  return (
    <div className="flex items-start gap-3 rounded-xl border border-dashed px-4 py-3 text-[13px]">
      <SparklesIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
      <div className="text-muted-foreground">
        <span className="font-medium text-foreground">
          Preview with sample data.
        </span>{" "}
        {children}{" "}
        <span className="whitespace-nowrap text-foreground/80">
          Planned for {STAGE_LABEL[stage].toLowerCase()}.
        </span>
      </div>
    </div>
  )
}

/** A section of a real page that shows sample data: rendered only when previews are on. */
export function PreviewOnly({ children }: { children: ReactNode }) {
  return useShowPreviews() ? <>{children}</> : null
}
