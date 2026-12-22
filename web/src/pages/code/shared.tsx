import { Badge } from "@/components/ui/badge"
import { langColor, langLabel, langShort } from "@/lib/lang"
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
  /** Its name, or its short form (`rs`). */
  withLabel?: boolean | "short"
}) {
  return (
    <span
      title={langLabel(lang)}
      className="inline-flex items-center gap-1.5 text-xs text-muted-foreground"
    >
      <span
        className="size-2 rounded-full"
        style={{ background: langColor(lang) }}
      />
      {withLabel === "short" ? (
        <span className="font-mono">{langShort(lang)}</span>
      ) : withLabel ? (
        langLabel(lang)
      ) : (
        <span className="sr-only">{langLabel(lang)}</span>
      )}
    </span>
  )
}

/** `path:line` where there may not be room for it: the folder gives way, the file and line stay. */
export function Location({ path, line }: { path: string; line?: number }) {
  const at = path.lastIndexOf("/") + 1
  return (
    <span className="flex min-w-0" title={line ? `${path}:${line}` : path}>
      {at > 0 && (
        <span className="min-w-0 shrink-[1000] truncate">
          {path.slice(0, at)}
        </span>
      )}
      <span className="min-w-0 truncate">
        {path.slice(at)}
        {line ? `:${line}` : ""}
      </span>
    </span>
  )
}

export { fileHref } from "@/lib/links"
