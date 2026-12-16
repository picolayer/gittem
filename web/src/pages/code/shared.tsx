import { Badge } from "@/components/ui/badge"
import { langColor, langLabel } from "@/lib/lang"
import { cn } from "@/lib/utils"

const KIND_CLS: Record<string, string> = {
  function: "text-chart-3 border-chart-3/30",
  method: "text-chart-3 border-chart-3/30",
  struct: "text-info border-info/30",
  class: "text-info border-info/30",
  enum: "text-chart-2 border-chart-2/30",
  trait: "text-primary border-primary/30",
  interface: "text-primary border-primary/30",
  type: "text-chart-5 border-chart-5/30",
  impl: "text-muted-foreground",
  module: "text-muted-foreground",
  const: "text-warning border-warning/30",
}

export function KindBadge({
  kind,
  className,
}: {
  kind: string
  className?: string
}) {
  return (
    <Badge
      variant="outline"
      className={cn("font-mono text-[10px]", KIND_CLS[kind], className)}
    >
      {kind}
    </Badge>
  )
}

export function LangDot({
  lang,
  withLabel,
}: {
  lang: string
  withLabel?: boolean
}) {
  return (
    <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
      <span
        className="size-2 rounded-full"
        style={{ background: langColor(lang) }}
      />
      {withLabel && langLabel(lang)}
    </span>
  )
}

export function fileHref(path: string, line?: number) {
  return `/code?tab=files&file=${encodeURIComponent(path)}${line ? `&line=${line}` : ""}`
}
