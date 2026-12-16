import { Link } from "react-router"
import { FileCode2Icon, GitCommitHorizontalIcon } from "lucide-react"

import { Pill } from "@/components/app/mock-ui"
import { Mono } from "@/components/app/page"
import { PreviewBanner } from "@/components/app/preview"
import { Card } from "@/components/ui/card"
import {
  CROSS_REPO_RESULTS,
  HISTORY_RESULTS,
  type SearchScope,
} from "@/mock/review"

/** Preview of org-wide and history search (spec §5.6). Sample data, independent of the live index. */
export function SearchScopeResults({
  scope,
  query,
}: {
  scope: Exclude<SearchScope, "This repo">
  query: string
}) {
  const shownQuery = query.trim() || "retry"
  return (
    <div className="flex flex-col gap-3">
      <PreviewBanner>
        Sample results for “{shownQuery}”. Search will cover text, regex,
        symbols, structural patterns and semantic queries across every repo you
        can read, and the same search is an MCP tool for agents.
      </PreviewBanner>
      {scope === "All repos" ? (
        <Card className="gap-0 py-0">
          {CROSS_REPO_RESULTS.map((r) => (
            <div
              key={r.repo + r.path}
              className="flex flex-col gap-1 border-b px-4 py-2.5 last:border-0"
            >
              <div className="flex flex-wrap items-center gap-2 text-xs">
                <Pill>{r.repo}</Pill>
                <span className="flex min-w-0 items-center gap-1 font-mono text-muted-foreground">
                  <FileCode2Icon className="size-3" />
                  <span className="truncate">
                    {r.path}:{r.line}
                  </span>
                </span>
                <span className="ml-auto text-[11px] text-muted-foreground">
                  {r.rank}
                </span>
              </div>
              <Mono className="truncate text-[12.5px]">{r.snippet}</Mono>
            </div>
          ))}
          <div className="border-t px-4 py-2 text-[11px] text-muted-foreground">
            4 of 37 matches in 5 repos · ranked for relevance, so agents get a
            few good hits rather than 500 grep lines
          </div>
        </Card>
      ) : (
        <Card className="gap-0 py-0">
          <div className="border-b px-4 py-2.5 text-xs text-muted-foreground">
            Life of <Mono className="text-foreground">retry_with_backoff</Mono>:{" "}
            <Mono>git log -S</Mono> without the wait, linked to intents and
            memory
          </div>
          {HISTORY_RESULTS.map((h) => (
            <div
              key={h.commit}
              className="flex items-center gap-3 border-b px-4 py-2.5 text-sm last:border-0"
            >
              <span className="w-14 shrink-0 text-xs text-muted-foreground">
                {h.at}
              </span>
              <GitCommitHorizontalIcon className="size-3.5 shrink-0 text-muted-foreground" />
              <Mono className="w-16 shrink-0 text-xs text-muted-foreground">
                {h.commit}
              </Mono>
              <Pill className="w-20 justify-center">{h.event}</Pill>
              <Mono className="shrink-0 text-[13px]">{h.symbol}</Mono>
              <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
                {h.note}
              </span>
              {h.intent !== "—" && (
                <Link
                  to={`/intents/${h.intent}`}
                  className="font-mono text-xs text-muted-foreground hover:text-foreground"
                >
                  {h.intent}
                </Link>
              )}
            </div>
          ))}
        </Card>
      )}
    </div>
  )
}
