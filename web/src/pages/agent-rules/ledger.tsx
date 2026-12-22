import { useMemo, useState } from "react"
import { MessagesSquareIcon } from "lucide-react"

import { api } from "@/api/client"
import { useApi } from "@/api/use-api"
import { EmptyState, Mono, SectionTitle } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { num, timeAgo } from "@/lib/format"

const plural = (n: number, w: string) => `${num(n)} ${w}${n === 1 ? "" : "s"}`
import { cn } from "@/lib/utils"
import { Pressable } from "@/components/ui/pressable"

/** What the context hooks told each agent session, item by item, with why. */
export function LedgerTab() {
  const res = useApi(() => api.ledger(500), [])
  const [session, setSession] = useState<string | null>(null)
  const all = useMemo(
    () => [...(res.data?.entries ?? [])].reverse(),
    [res.data]
  )
  const rows = session ? all.filter((e) => e.session === session) : all
  const sessions = new Set(all.map((e) => e.session).filter(Boolean)).size
  const chars = rows.reduce((n, e) => n + e.chars, 0)
  return (
    <div className="flex flex-col gap-3">
      {res.error && !res.data && (
        <p className="text-sm text-destructive">{res.error}</p>
      )}
      {res.data && !all.length && (
        <EmptyState icon={MessagesSquareIcon} title="Nothing told yet">
          When an agent with gittem's hooks starts, reads, edits, runs tests or
          stops, what it's told and why shows up here.
        </EmptyState>
      )}
      {all.length > 0 && (
        <SectionTitle
          right={
            session && (
              <Pressable
                onClick={() => setSession(null)}
                className="text-xs text-muted-foreground hover:text-foreground"
              >
                All sessions
              </Pressable>
            )
          }
        >
          {plural(rows.length, "answer")}
          {session
            ? ` in session ${session.slice(0, 8)}`
            : ` in ${plural(sessions, "session")}`}
          {" · "}about {num(Math.round(chars / 4))} tokens
        </SectionTitle>
      )}
      {rows.length > 0 && (
        <ul className="flex flex-col divide-y rounded-xl border bg-card">
          {rows.map((e) => (
            <li
              key={`${e.ts}-${e.session}-${e.moment}`}
              className="flex flex-col gap-1 px-4 py-2.5"
            >
              <div className="flex min-w-0 items-center gap-3 text-[13px]">
                <Badge
                  variant="outline"
                  className="w-24 shrink-0 justify-center text-[10px]"
                >
                  {e.moment.replace("_", " ")}
                </Badge>
                <span className="min-w-0 flex-1 truncate font-mono text-[12px] text-muted-foreground">
                  {e.path && e.cwd && e.path.startsWith(`${e.cwd}/`)
                    ? e.path.slice(e.cwd.length + 1)
                    : (e.path ?? "")}
                </span>
                {(e.deny || e.block) && (
                  <span className="shrink-0 text-xs text-warning">
                    {e.deny ? "denied" : "held the stop"}
                  </span>
                )}
                <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                  {e.items.length
                    ? `${num(e.items.length)} item${e.items.length === 1 ? "" : "s"} · ${num(e.chars)} chars`
                    : "nothing to say"}
                </span>
                <span className="w-14 shrink-0 text-right text-xs text-muted-foreground tabular-nums">
                  {e.ms} ms
                </span>
                {e.session ? (
                  <Pressable
                    onClick={() => setSession(e.session)}
                    className={cn(
                      "w-20 shrink-0 truncate text-right font-mono text-[11px] text-muted-foreground hover:text-foreground",
                      session === e.session && "text-foreground"
                    )}
                    title={`${e.agent ?? "agent"} · session ${e.session}`}
                  >
                    {e.session.slice(0, 8)}
                  </Pressable>
                ) : (
                  <span className="w-20 shrink-0" />
                )}
                <span className="w-16 shrink-0 text-right text-xs text-muted-foreground">
                  {timeAgo(e.ts)}
                </span>
              </div>
              {e.items.length > 0 && (
                <ul className="flex flex-col gap-0.5 pl-[6.75rem] text-[11.5px]">
                  {e.items.map((i) => (
                    <li key={i.key} className="flex min-w-0 gap-2">
                      <span className="shrink-0">{i.reason}</span>
                      <Mono className="min-w-0 truncate text-muted-foreground">
                        {i.key}
                      </Mono>
                    </li>
                  ))}
                </ul>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
