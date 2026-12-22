import { memo, useMemo, useLayoutEffect, useRef } from "react"

import type { JobLogLine } from "@/api/types"
import { clockTime } from "@/lib/format"
import { cn } from "@/lib/utils"

const STREAM_CLS: Record<JobLogLine["stream"], string> = {
  stdout: "text-neutral-200",
  stderr: "text-rose-300/90",
  system: "text-neutral-400",
}

/** Lines per block. A block that is full never renders again. */
const BLOCK = 100

const Block = memo(
  function Block({ lines, live }: { lines: JobLogLine[]; live: boolean }) {
    return (
      <div
        // The browser skips laying out blocks out of view; the last ones are always laid out,
        // so following the end lands on the end.
        className={cn(!live && "[content-visibility:auto]")}
        style={{ containIntrinsicSize: `auto ${lines.length * 20}px` }}
      >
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
      </div>
    )
  },
  (a, b) =>
    a.live === b.live &&
    a.lines.length === b.lines.length &&
    a.lines[0] === b.lines[0] &&
    a.lines.at(-1) === b.lines.at(-1)
)

/** Lines in blocks by their number, so a block keeps its place when older lines are dropped. */
function blocks(lines: JobLogLine[]) {
  const out: { id: number; lines: JobLogLine[] }[] = []
  for (const l of lines) {
    const id = Math.floor(l.seq / BLOCK)
    const last = out.at(-1)
    if (last?.id === id) last.lines.push(l)
    else out.push({ id, lines: [l] })
  }
  return out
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
  const parts = useMemo(() => blocks(lines), [lines])

  useLayoutEffect(() => {
    const el = ref.current
    if (el && stick.current) el.scrollTop = el.scrollHeight
  }, [lines])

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
      {parts.map((b, i) => (
        <Block key={b.id} lines={b.lines} live={i >= parts.length - 2} />
      ))}
      {running && (
        <span className="mt-1 inline-block h-4 w-2 animate-pulse bg-neutral-400" />
      )}
    </div>
  )
}
