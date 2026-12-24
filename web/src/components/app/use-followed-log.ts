import { useEffect, useState } from "react"

import { withSignal } from "@/api/client"
import type { JobLogLine, LocalServiceLine } from "@/api/types"

interface Page {
  lines: LocalServiceLine[]
  /** The newest line's number. */
  seq: number
  /** The hub process that numbered them: another one starts from 1 again. */
  run: number
}

/** Follows output with long polls while it is on screen. `read` gives the lines after a number;
 * another `id` is another output, and starts empty. */
export function useFollowedLog(
  id: string,
  read: (since: number) => Promise<Page>
): JobLogLine[] {
  const [lines, setLines] = useState<JobLogLine[]>([])
  useEffect(() => {
    const abort = new AbortController()
    const { signal } = abort
    let since = 0
    let run: number | null = null
    // Added to the hub's numbers, so that they go on over a restart.
    let shift = 0
    let last = 0
    const add = (more: JobLogLine[]) => {
      last = more.at(-1)?.seq ?? last
      setLines((prev) => [...prev, ...more].slice(-3000))
    }
    const loop = async () => {
      while (!signal.aborted) {
        try {
          // The hub holds the request until there is a line: `abort` ends it.
          const r = await withSignal(signal, () => read(since))
          if (signal.aborted) return
          if (run !== null && run !== r.run) {
            // These are the lines after a number of the last hub's: ask for all of them.
            run = r.run
            since = 0
            if (last) {
              const text = "the hub restarted: its output since then"
              add([{ seq: last + 1, ts: Date.now(), stream: "system", text }])
              shift = last
            }
            continue
          }
          run = r.run
          if (r.lines.length)
            add(r.lines.map((l) => ({ ...l, seq: l.seq + shift, ts: l.at })))
          since = Math.max(since, r.seq)
          if (!since) await new Promise((res) => setTimeout(res, 1000))
        } catch {
          if (signal.aborted) return
          await new Promise((res) => setTimeout(res, 2000))
        }
      }
    }
    void loop()
    return () => abort.abort()
    // `read` is a new function at each render: `id` says when it reads something else.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id])
  return lines
}
