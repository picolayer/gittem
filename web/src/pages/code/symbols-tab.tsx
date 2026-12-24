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
import { usePrefs, useShowPreviews } from "@/lib/prefs"
import { currentProjectId, useHub } from "@/api/store"
import type { CodeSymbol, ElsewhereUse } from "@/api/types"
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
import { fileHref, KindBadge, LangDot, Location } from "./shared"
import { SearchScopeResults } from "./search-scope"
import { Segmented } from "@/components/app/mock-ui"
import { SEARCH_SCOPES, type SearchScope } from "@/mock/review"
import { Pressable } from "@/components/ui/pressable"

/** Why it's like this: the notes on it, the commits that changed it, the docs that name it. */
function Why({ anchor }: { anchor: string }) {
  const res = useApi(() => api.why(anchor), [anchor])
  const w = res.data
  if (!w || (!w.notes.length && !w.commits.length && !w.docs.length))
    return null
  return (
    <div className="flex flex-col gap-2">
      <div className="text-xs font-semibold tracking-wider text-muted-foreground uppercase">
        Why it's like this
      </div>
      {w.notes.map((n) => (
        <div key={n.id} className="rounded-md border bg-muted/20 px-3 py-2">
          <div className="text-[11px] text-muted-foreground">
            {n.kind} note {n.relation}
            {n.proposed ? " · proposed by an agent" : ""}
          </div>
          <p className="line-clamp-4 text-[12.5px] whitespace-pre-line">
            {n.text}
          </p>
        </div>
      ))}
      {w.commits.length > 0 && (
        <ul className="flex flex-col gap-1 text-[12px]">
          {w.commits.slice(0, 8).map((c) => (
            <li key={c.commit} className="flex min-w-0 items-baseline gap-2">
              <span className="shrink-0 font-mono text-[11px] text-muted-foreground">
                {c.commit.slice(0, 8)}
              </span>
              <span className="min-w-0 truncate" title={c.body || c.subject}>
                {c.subject}
              </span>
              {c.url && (
                <a
                  href={c.url}
                  target="_blank"
                  rel="noreferrer"
                  className="shrink-0 text-muted-foreground hover:text-foreground hover:underline"
                >
                  #{c.pr}
                </a>
              )}
              <span className="ml-auto shrink-0 text-[11px] text-muted-foreground">
                {c.author} · {c.date}
              </span>
            </li>
          ))}
        </ul>
      )}
      {w.docs.length > 0 && (
        <div className="flex flex-wrap gap-1.5 text-[11px]">
          <span className="text-muted-foreground">Named in</span>
          {w.docs.map((d) => (
            <Link
              key={d.doc}
              to={fileHref(d.doc, d.lines[0] ?? 1)}
              className="font-mono hover:underline"
            >
              {d.doc}
              {d.lines.length ? `:${d.lines[0]}` : ""}
            </Link>
          ))}
        </div>
      )}
    </div>
  )
}

/** Uses in other worktrees and open pull requests: removing or renaming it breaks them. */
function Elsewhere({ name }: { name: string }) {
  const root = useHub((st) => st.projects[currentProjectId(st) ?? ""]?.path)
  const res = useApi(
    () => (root ? api.elsewhere(name, root) : Promise.resolve({ uses: [] })),
    [name, root]
  )
  const uses = res.data?.uses ?? []
  if (!uses.length) return null
  return (
    <div className="flex flex-col gap-2">
      <div className="text-xs font-semibold tracking-wider text-muted-foreground uppercase">
        Used by work in flight
      </div>
      <ul className="flex flex-col gap-1 text-[12px]">
        {uses.map((u) => (
          <li key={`${u.where}|${u.at}`} className="flex min-w-0 gap-2">
            <span className="shrink-0 text-muted-foreground">{u.where}</span>
            <span className="min-w-0 truncate font-mono">{u.at}</span>
          </li>
        ))}
      </ul>
      <p className="text-xs text-muted-foreground">
        These aren't in this checkout yet: removing or renaming it breaks them
        when both merge.
      </p>
    </div>
  )
}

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

        {data.elsewhere?.spelled && (
          <OtherName
            title={`As ${data.elsewhere.spelled.name}, in other languages`}
            word={data.elsewhere.spelled.name}
            uses={data.elsewhere.spelled.uses}
          />
        )}
        {data.elsewhere?.routes?.map((r) => (
          <OtherName
            key={r.route}
            title={`Code with its route, ${r.route}`}
            word=""
            uses={r.uses}
          />
        ))}

        <Elsewhere name={s.name} />

        <Why
          anchor={`${s.path}#${s.container ? `${s.container}.` : ""}${s.name}`}
        />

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

/** Uses without the symbol's own name: another language's spelling, or a route's path. */
function OtherName({
  title,
  word,
  uses,
}: {
  title: string
  word: string
  uses: ElsewhereUse[]
}) {
  return (
    <div className="flex flex-col gap-2">
      <div className="text-xs font-semibold text-muted-foreground">{title}</div>
      {uses.length === 0 && (
        <div className="text-sm text-muted-foreground">No use found.</div>
      )}
      <div className="gm-scroll flex max-h-60 flex-col gap-1.5 overflow-auto pr-1">
        {uses.map((u) => (
          <Link
            key={`${u.path}:${u.line}`}
            to={fileHref(u.path, u.line)}
            className="shrink-0 rounded-lg border bg-muted/20 px-3 py-2 font-mono transition-colors hover:border-primary/40"
          >
            <div className="text-[11px] text-muted-foreground">
              {u.path}:{u.line}
            </div>
            <div className="mt-1 truncate text-[12.5px]">
              {highlight(u.snippet, word)}
            </div>
          </Link>
        ))}
      </div>
    </div>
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
  // The other scopes are planned and show samples: only with previews on.
  const previews = useShowPreviews()
  const scope: SearchScope = !previews
    ? "This repo"
    : scopeParam === "repos"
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
        {previews && (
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
        )}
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
          <SearchScopeResults scope={scope} />
        ) : (
          <Card className="gm-scroll min-h-0 flex-1 overflow-auto py-0">
            <Table containerClassName="overflow-visible">
              <TableHeader className="sticky top-0 z-10 bg-card">
                <TableRow>
                  <TableHead className="w-[38%] pl-4">Symbol</TableHead>
                  <TableHead className="w-28">Kind</TableHead>
                  <TableHead>Location</TableHead>
                  <TableHead className="w-20 pr-4 text-right">Lang</TableHead>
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
                      {/* The row's click for a mouse; this for the keyboard. */}
                      <Pressable
                        aria-pressed={s.id === selected}
                        onClick={(e) => {
                          e.stopPropagation()
                          update({ symbol: s.id })
                        }}
                        className="rounded-sm text-left outline-hidden focus-visible:ring-2 focus-visible:ring-ring"
                      >
                        {s.container && (
                          <span className="text-muted-foreground">
                            {s.container}::
                          </span>
                        )}
                        <span className="font-medium">{s.name}</span>
                      </Pressable>
                    </TableCell>
                    <TableCell>
                      <KindBadge kind={s.kind} />
                    </TableCell>
                    <TableCell className="max-w-0 font-mono text-xs text-muted-foreground">
                      <Location path={s.path} line={s.line} />
                    </TableCell>
                    <TableCell className="pr-4 text-right">
                      <LangDot lang={s.lang} withLabel="short" />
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
