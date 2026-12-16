import { useDeferredValue, useState } from "react"
import { Link, useSearchParams } from "react-router"
import {
  CrosshairIcon,
  FileCode2Icon,
  LocateFixedIcon,
  RadarIcon,
  SearchIcon,
  SquareFunctionIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { usePrefs } from "@/lib/prefs"
import { useHub } from "@/api/store"
import type { CodeSymbol } from "@/api/types"
import { useApi } from "@/api/use-api"
import { EmptyState } from "@/components/app/page"
import { SidePanel } from "@/components/app/panels"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Skeleton } from "@/components/ui/skeleton"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { basename, dirname } from "@/lib/format"
import { cn } from "@/lib/utils"
import { fileHref, KindBadge, LangDot } from "./shared"
import { SearchScopeResults } from "./search-scope"
import { Segmented } from "@/components/app/mock-ui"
import { SEARCH_SCOPES, type SearchScope } from "@/mock/review"

function SymbolDetailPanel({ id }: { id: string }) {
  const { data, error, loading } = useApi(() => api.symbol(id), [id])
  if (loading && !data) {
    return (
      <Card>
        <CardContent className="flex flex-col gap-3">
          <Skeleton className="h-6 w-1/2" />
          <Skeleton className="h-4 w-3/4" />
          <Skeleton className="h-32" />
        </CardContent>
      </Card>
    )
  }
  if (error || !data)
    return (
      <EmptyState icon={SquareFunctionIcon} title="Symbol not found">
        {error}
      </EmptyState>
    )
  const s = data.symbol
  return (
    <Card className="gap-4">
      <CardHeader>
        <div className="flex items-center gap-2">
          <KindBadge kind={s.kind} />
          <LangDot lang={s.lang} withLabel />
        </div>
        <CardTitle className="font-mono text-lg">
          {s.container && (
            <span className="text-muted-foreground">{s.container}::</span>
          )}
          {s.name}
        </CardTitle>
        <CardDescription>
          <Link
            to={fileHref(s.path, s.line)}
            className="inline-flex items-center gap-1.5 font-mono text-xs hover:text-primary"
          >
            <LocateFixedIcon className="size-3.5" />
            {s.path}:{s.line}–{s.end_line}
          </Link>
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-5">
        <div className="grid grid-cols-2 gap-2">
          <div className="rounded-lg border bg-muted/30 px-3 py-2">
            <div className="text-xs text-muted-foreground">References</div>
            <div className="text-xl font-semibold tabular-nums">
              {data.references.length}
            </div>
          </div>
          <div className="rounded-lg border border-warning/30 bg-warning/[0.06] px-3 py-2">
            <div className="flex items-center gap-1 text-xs text-warning">
              <RadarIcon className="size-3.5" /> Blast radius
            </div>
            <div className="text-xl font-semibold tabular-nums">
              {data.impacted_files.length}{" "}
              <span className="text-sm font-normal text-muted-foreground">
                files
              </span>
            </div>
          </div>
        </div>

        <div className="flex flex-col gap-2">
          <div className="text-xs font-semibold tracking-wider text-muted-foreground uppercase">
            References
          </div>
          {data.references.length === 0 && (
            <div className="text-sm text-muted-foreground">
              No references found.
            </div>
          )}
          <div className="gm-scroll flex max-h-80 flex-col gap-1.5 overflow-auto pr-1">
            {data.references.map((r, i) => (
              <Link
                key={`${r.path}:${r.line}:${r.col}:${i}`}
                to={fileHref(r.path, r.line)}
                className="group shrink-0 rounded-lg border bg-muted/20 px-3 py-2 transition-colors hover:border-primary/40"
              >
                <div className="flex items-center gap-1.5 font-mono text-[11px] text-muted-foreground group-hover:text-primary">
                  <FileCode2Icon className="size-3" />
                  {r.path}:{r.line}
                </div>
                <div className="mt-1 truncate font-mono text-[12.5px]">
                  {highlight(r.snippet.trim(), s.name)}
                </div>
              </Link>
            ))}
          </div>
        </div>

        <div className="flex flex-col gap-2">
          <div className="text-xs font-semibold tracking-wider text-muted-foreground uppercase">
            Impacted files
          </div>
          <div className="flex flex-wrap gap-1.5">
            {data.impacted_files.length === 0 && (
              <div className="text-sm text-muted-foreground">
                Nothing else depends on it.
              </div>
            )}
            {data.impacted_files.map((f) => (
              <Link
                key={f}
                to={fileHref(f)}
                className="rounded-md border bg-card px-2 py-1 font-mono text-[11px] transition-colors hover:border-warning/50 hover:text-warning"
                title={f}
              >
                <span className="text-muted-foreground">
                  {dirname(f) && dirname(f) + "/"}
                </span>
                {basename(f)}
              </Link>
            ))}
          </div>
        </div>
      </CardContent>
    </Card>
  )
}

function highlight(text: string, word: string) {
  const i = text.indexOf(word)
  if (i === -1 || !word) return text
  return (
    <>
      {text.slice(0, i)}
      <mark className="rounded bg-foreground/15 px-0.5 text-foreground">
        {word}
      </mark>
      {text.slice(i + word.length)}
    </>
  )
}

export function SymbolsTab({ active = true }: { active?: boolean }) {
  const [params, setParams] = useSearchParams()
  const codeVersion = useHub((s) => s.codeVersion)
  const hideTests = usePrefs((s) => s.hideTests)
  const [q, setQ] = useState(params.get("q") ?? "")
  // The local index answers in well under a millisecond, so search on every keystroke.
  // A deferred value keeps typing responsive if rendering a large result list is slow.
  const debounced = useDeferredValue(q)
  const selected = params.get("symbol")
  const scopeParam = params.get("scope")
  const scope: SearchScope =
    scopeParam === "repos"
      ? "All repos"
      : scopeParam === "history"
        ? "History"
        : "This repo"

  const { data, loading, error } = useApi<CodeSymbol[]>(
    () => api.symbols(debounced, 100, !hideTests),
    [debounced, codeVersion, hideTests]
  )

  const update = (patch: Record<string, string | null>) => {
    const next = new URLSearchParams(params)
    for (const [k, v] of Object.entries(patch)) {
      if (v === null) next.delete(k)
      else next.set(k, v)
    }
    next.set("tab", "symbols")
    setParams(next, { replace: true })
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-6">
      <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <Segmented
            value={scope}
            options={SEARCH_SCOPES}
            onChange={(v) =>
              update({
                scope:
                  v === "All repos"
                    ? "repos"
                    : v === "History"
                      ? "history"
                      : null,
              })
            }
            render={(v) => (
              <>
                {v}
                {v !== "This repo" && (
                  <span className="rounded border px-1 text-[9px] tracking-wide text-muted-foreground uppercase">
                    preview
                  </span>
                )}
              </>
            )}
          />
          <span className="text-xs text-muted-foreground">
            {scope === "This repo"
              ? "Live index on this hub"
              : "Sample results: search across every repo, branch and commit is planned"}
          </span>
        </div>
        <div className="relative">
          <SearchIcon className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            value={q}
            onChange={(e) => {
              setQ(e.target.value)
              update({ q: e.target.value || null })
            }}
            placeholder={
              scope === "This repo"
                ? "Search symbols: handler, Order, place_order…"
                : "Search all repos & history: where do we retry HTTP calls?"
            }
            className="h-10 pl-9 font-mono"
            autoFocus
          />
        </div>
        {scope !== "This repo" ? (
          <SearchScopeResults scope={scope} query={debounced} />
        ) : (
          <Card className="gm-scroll min-h-0 flex-1 overflow-auto py-0">
            <Table containerClassName="overflow-visible">
              <TableHeader className="sticky top-0 z-10 bg-card">
                <TableRow>
                  <TableHead className="w-[38%] pl-4">Symbol</TableHead>
                  <TableHead className="w-28">Kind</TableHead>
                  <TableHead>Location</TableHead>
                  <TableHead className="w-14 pr-4 text-right">Lang</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody data-results-for={loading ? undefined : debounced}>
                {loading &&
                  !data &&
                  Array.from({ length: 8 }).map((_, i) => (
                    <TableRow key={i}>
                      <TableCell colSpan={4} className="px-4">
                        <Skeleton className="h-5" />
                      </TableCell>
                    </TableRow>
                  ))}
                {error && (
                  <TableRow>
                    <TableCell
                      colSpan={4}
                      className="px-4 py-8 text-center text-muted-foreground"
                    >
                      {error}
                    </TableCell>
                  </TableRow>
                )}
                {data?.length === 0 && (
                  <TableRow>
                    <TableCell
                      colSpan={4}
                      className="px-4 py-8 text-center text-muted-foreground"
                    >
                      No symbols match “{debounced}”.
                    </TableCell>
                  </TableRow>
                )}
                {data?.map((s) => (
                  <TableRow
                    key={s.id}
                    onClick={() => update({ symbol: s.id })}
                    data-state={s.id === selected ? "selected" : undefined}
                    className={cn(
                      "cursor-pointer",
                      s.id === selected && "bg-muted hover:bg-muted"
                    )}
                  >
                    <TableCell className="pl-4 font-mono text-[13px]">
                      {s.container && (
                        <span className="text-muted-foreground">
                          {s.container}::
                        </span>
                      )}
                      <span className="font-medium">{s.name}</span>
                    </TableCell>
                    <TableCell>
                      <KindBadge kind={s.kind} />
                    </TableCell>
                    <TableCell className="max-w-0 truncate font-mono text-xs text-muted-foreground">
                      {s.path}:{s.line}
                    </TableCell>
                    <TableCell className="pr-4 text-right">
                      <LangDot lang={s.lang} />
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </Card>
        )}
      </div>
      {active && scope === "This repo" && (
        <SidePanel flat className="w-[400px] 2xl:w-[460px]">
          {selected ? (
            <SymbolDetailPanel id={selected} />
          ) : (
            <EmptyState icon={CrosshairIcon} title="Pick a symbol">
              See where it's defined, every reference, and which files would be
              affected by a change: its blast radius.
            </EmptyState>
          )}
        </SidePanel>
      )}
    </div>
  )
}
