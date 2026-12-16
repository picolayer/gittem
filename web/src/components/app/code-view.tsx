import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react"

import { cn } from "@/lib/utils"
import { useVirtual } from "@/lib/use-virtual"

const KEYWORDS = new Set(
  (
    "fn let mut pub use mod struct enum impl trait match if else for while loop return async await move ref self Self crate super where type const static dyn as in break continue unsafe extern " +
    "def class import from return lambda yield with try except finally raise pass None True False and or not is elif global nonlocal " +
    "function const let var export default interface extends implements new this typeof instanceof null undefined true false throw catch switch case package func go defer chan map range struct select"
  ).split(" ")
)

type Tok = { t: string; c?: string }

function tokenize(line: string): Tok[] {
  const out: Tok[] = []
  const re =
    /(\/\/.*$|#(?!\[).*$|"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|`(?:[^`\\]|\\.)*`|\b\d[\d_.]*\b|\b[A-Za-z_][A-Za-z0-9_]*\b)/g
  let last = 0
  let m: RegExpExecArray | null
  while ((m = re.exec(line))) {
    if (m.index > last) out.push({ t: line.slice(last, m.index) })
    const s = m[0]
    let c: string | undefined
    if (s.startsWith("//") || s.startsWith("#"))
      c = "text-muted-foreground/80 italic"
    else if (/^["'`]/.test(s)) c = "text-success/80"
    else if (/^\d/.test(s)) c = "text-warning/80"
    else if (KEYWORDS.has(s)) c = "text-foreground font-medium"
    else if (/^[A-Z]/.test(s)) c = "text-foreground"
    else if (line[m.index + s.length] === "(") c = "text-foreground/95"
    out.push({ t: s, c })
    last = m.index + s.length
  }
  if (last < line.length) out.push({ t: line.slice(last) })
  return out
}

export function CodeView({
  content,
  highlight,
  className,
}: {
  content: string
  highlight?: { from: number; to: number } | null
  className?: string
}) {
  const { lines, widest } = useMemo(() => {
    const lines = content.split("\n")
    let widest = 0
    for (const l of lines) if (l.length > widest) widest = l.length
    return { lines, widest: Math.min(widest, 4000) }
  }, [content])
  const container = useRef<HTMLDivElement>(null)
  const probe = useRef<HTMLDivElement>(null)
  // Rows are one line each; their height follows the font size the caller picked.
  const [rowH, setRowH] = useState(20)
  useLayoutEffect(() => {
    const h = probe.current?.getBoundingClientRect().height
    if (h && Math.abs(h - rowH) > 0.1) setRowH(h)
  }, [rowH, className])
  const { start, end, total, offset } = useVirtual(
    container,
    lines.length,
    rowH
  )

  useEffect(() => {
    const el = container.current
    if (!highlight || !el) return
    const y = (highlight.from - 1) * rowH
    const far = Math.abs(el.scrollTop - y) > el.clientHeight * 3
    el.scrollTo({
      top: Math.max(0, y - el.clientHeight / 3),
      behavior: far ? "instant" : "smooth",
    })
  }, [highlight, content, rowH])

  const gutter = String(lines.length).length + 3
  return (
    <div
      ref={container}
      className={cn(
        "gm-scroll relative overflow-auto font-mono text-[12.5px] leading-[1.6]",
        className
      )}
    >
      <div
        ref={probe}
        aria-hidden
        className="pointer-events-none invisible absolute"
      >
        0
      </div>
      <div
        className="relative"
        style={{
          height: total,
          minWidth: `calc(${gutter + widest}ch + 3.5rem)`,
        }}
      >
        <div className="absolute inset-x-0" style={{ top: offset }}>
          {lines.slice(start, end).map((line, k) => {
            const n = start + k + 1
            const hl = highlight && n >= highlight.from && n <= highlight.to
            return (
              <div
                key={n}
                data-line={n}
                className={cn("flex", hl && "bg-foreground/[0.06]")}
                style={{ height: rowH }}
              >
                <span
                  className={cn(
                    "sticky left-0 shrink-0 border-r bg-card pr-3 pl-4 text-right text-muted-foreground/60 select-none",
                    hl && "bg-muted text-foreground"
                  )}
                  style={{ width: `${gutter}ch`, boxSizing: "content-box" }}
                >
                  {n}
                </span>
                <span className="pr-6 pl-4 whitespace-pre text-foreground/70">
                  {tokenize(
                    line.length > 4000 ? line.slice(0, 4000) + " …" : line
                  ).map((tk, j) =>
                    tk.c ? (
                      <span key={j} className={tk.c}>
                        {tk.t}
                      </span>
                    ) : (
                      tk.t
                    )
                  )}
                </span>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
