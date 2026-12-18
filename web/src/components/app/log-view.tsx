import { useEffect, useRef } from "react"

import type { JobLogLine } from "@/api/types"
import { clockTime } from "@/lib/format"
import { cn } from "@/lib/utils"

const STREAM_CLS: Record<JobLogLine["stream"], string> = {
  stdout: "text-neutral-200",
  stderr: "text-rose-300/90",
  system: "text-neutral-400",
}

export function LogView({
  lines,
  running,
}: {
  lines: JobLogLine[]
  running: boolean
}) {
  const ref = useRef<HTMLDivElement>(null)
  const stick = useRef(true)

  useEffect(() => {
    const el = ref.current
    if (el && stick.current) el.scrollTop = el.scrollHeight
  }, [lines.length])

  return (
    <div
      ref={ref}
      onScroll={(e) => {
        const el = e.currentTarget
        stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40
      }}
      className="gm-scroll h-full min-h-80 overflow-auto rounded-xl border border-term-border bg-term p-4 font-mono text-[12.5px] leading-relaxed"
    >
      {lines.length === 0 && (
        <div className="text-neutral-500">
          {running ? "Waiting for output…" : "No output."}
        </div>
      )}
      {lines.map((l) => (
        <div key={l.seq} className="flex gap-3 whitespace-pre-wrap">
          <span className="shrink-0 text-neutral-600 tabular-nums select-none">
            {clockTime(l.ts)}
          </span>
          <span className={cn("min-w-0 break-all", STREAM_CLS[l.stream])}>
            {l.stream === "system" && (
              <span className="text-neutral-500">› </span>
            )}
            {l.text}
          </span>
        </div>
      ))}
      {running && (
        <span className="mt-1 inline-block h-4 w-2 animate-pulse bg-neutral-400" />
      )}
    </div>
  )
}
