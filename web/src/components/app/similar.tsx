import { Loader2Icon } from "lucide-react"

import { api } from "@/api/client"
import type { SimilarHit } from "@/api/types"
import { useApi } from "@/api/use-api"
import { Badge } from "@/components/ui/badge"
import { num, timeAgo } from "@/lib/format"

const KIND = { issue: "issue", pull_request: "pull request" } as const

/** Issues and pull requests like one, or like a text, and who is on the issue already. */
export function SimilarPanel({
  number,
  title,
  now,
}: {
  number?: number
  title?: string
  now: number
}) {
  const res = useApi(() => api.similar({ number, title }), [number, title])
  const v = res.data
  if (!v)
    return res.error ? (
      <p className="py-2 text-xs text-destructive">{res.error}</p>
    ) : (
      <p className="flex items-center gap-2 py-2 text-xs text-muted-foreground">
        <Loader2Icon className="size-3.5 animate-spin" /> Comparing. The first
        time, all open issues are read from GitHub.
      </p>
    )
  const { read } = v
  return (
    <div className="mt-1 flex min-w-0 flex-col gap-2.5 rounded-lg border bg-muted/30 p-3 text-xs">
      {v.on_it.length > 0 && (
        <div className="flex flex-col gap-0.5">
          <p className="font-medium">On it already</p>
          <ul className="flex flex-col gap-0.5">
            {v.on_it.map((o) => (
              <li key={o.text} className="break-words">
                {o.url ? (
                  <a
                    href={o.url}
                    target="_blank"
                    rel="noreferrer"
                    className="hover:underline"
                  >
                    {o.text}
                  </a>
                ) : (
                  o.text
                )}
              </li>
            ))}
          </ul>
        </div>
      )}
      <div className="flex flex-col gap-1.5">
        <p className="font-medium">Similar</p>
        {v.similar.length === 0 && (
          <p className="text-muted-foreground">
            {read.at ? "Nothing like it." : (read.error ?? "Still reading.")}
          </p>
        )}
        <ul className="flex flex-col gap-2">
          {v.similar.map((h) => (
            <Hit key={h.number} hit={h} now={now} />
          ))}
        </ul>
      </div>
      {read.at !== null && (
        <p className="text-[11px] text-muted-foreground">
          By the words they share, among {num(read.issues)} issues and{" "}
          {num(read.pull_requests)} pull requests: open ones, and those closed
          in the last 90 days.
          {read.error && ` ${read.error}`}
        </p>
      )}
    </div>
  )
}

function Hit({ hit: h, now }: { hit: SimilarHit; now: number }) {
  return (
    <li className="min-w-0">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
        <span className="font-mono text-muted-foreground">#{h.number}</span>
        <a
          href={h.url}
          target="_blank"
          rel="noreferrer"
          className="min-w-0 break-words hover:underline"
        >
          {h.title}
        </a>
        {h.strong && (
          <Badge variant="outline" className="h-5 text-[10.5px]">
            near match
          </Badge>
        )}
      </div>
      <p className="break-words text-muted-foreground">
        {h.state}
        {h.duplicate_of && ` as a duplicate of #${h.duplicate_of}`}{" "}
        {KIND[h.kind]}, updated {timeAgo(h.updated_at, now)}
        {h.shares.length > 0 && <>, shares {h.shares.join(", ")}</>}
      </p>
      {h.via?.map((x) => (
        <p key={x.number} className="break-words text-muted-foreground">
          {x.kind === "issue" ? "its duplicate" : "pull request"} #{x.number}{" "}
          {x.title} ({x.state})
        </p>
      ))}
    </li>
  )
}
