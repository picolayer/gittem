import { useEffect, useMemo, useRef, useState } from "react"
import type { CodeSymbol } from "@/api/types"
import { Link, useNavigate, useSearchParams } from "react-router"
import {
  ArrowDownIcon,
  ArrowLeftIcon,
  ArrowUpIcon,
  FileCode2Icon,
  ListTreeIcon,
  SearchIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { usePrefs } from "@/lib/prefs"
import { useVirtual } from "@/lib/use-virtual"
import { useHub } from "@/api/store"
import type { CodeFileInfo } from "@/api/types"
import { useApi } from "@/api/use-api"
import { CodeView } from "@/components/app/code-view"
import { EmptyState } from "@/components/app/page"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { PanelHeader, SidePanel } from "@/components/app/panels"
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
import { basename, dirname, num } from "@/lib/format"
import { cn } from "@/lib/utils"
import { fileHref, KindBadge, LangDot } from "./shared"
import { Pressable } from "@/components/ui/pressable"

const PAGE = 200

type SortKey = keyof Pick<
  CodeFileInfo,
  "path" | "symbols" | "lines" | "fan_in" | "fan_out"
>
type Sort = { key: SortKey; desc: boolean }

function Th({
  k,
  sort,
  onSort,
  children,
  right,
}: {
  k: SortKey
  sort: Sort
  onSort: (s: Sort) => void
  children: React.ReactNode
  right?: boolean
}) {
  return (
    <TableHead
      className={cn(
        right && "text-right",
        k === "path" && "pl-4",
        k === "fan_out" && "pr-4"
      )}
    >
      <Pressable
        className={cn(
          "inline-flex items-center gap-1 hover:text-foreground",
          sort.key === k && "text-foreground"
        )}
        onClick={() =>
          onSort({ key: k, desc: sort.key === k ? !sort.desc : k !== "path" })
        }
      >
        {children}
        {sort.key === k &&
          (sort.desc ? (
            <ArrowDownIcon className="size-3" />
          ) : (
            <ArrowUpIcon className="size-3" />
          ))}
      </Pressable>
    </TableHead>
  )
}

function FileViewer({
  path,
  line,
  active,
}: {
  path: string
  line: number | null
  active: boolean
}) {
  const [, setParams] = useSearchParams()
  const { data, error, loading } = useApi(() => api.codeFile(path), [path])
  const [picked, setPicked] = useState<{
    key: string
    from: number
    to: number
  } | null>(null)
  const urlKey = `${path}:${line ?? ""}`
  // An outline click wins until the URL (file/line) changes again.
  const selLine =
    picked?.key === urlKey ? picked : line ? { from: line, to: line } : null

  const symbols = useMemo(
    () => [...(data?.symbols ?? [])].sort((a, b) => a.line - b.line),
    [data]
  )
  const fresh = data?.path === path ? data : null

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-3">
        <Button
          variant="ghost"
          size="sm"
          onClick={() => setParams({ tab: "files" })}
        >
          <ArrowLeftIcon /> Files
        </Button>
        <div className="truncate font-mono text-sm">
          <span className="text-muted-foreground">
            {dirname(path) && dirname(path) + "/"}
          </span>
          <span className="font-medium">{basename(path)}</span>
        </div>
        {fresh && <LangDot lang={fresh.lang} withLabel />}
      </div>
      <div className="flex flex-col gap-4">
        <Card className="overflow-hidden py-0">
          {loading && !fresh && (
            <div className="flex flex-col gap-2 p-4">
              {Array.from({ length: 14 }).map((_, i) => (
                <Skeleton
                  key={i}
                  className="h-4"
                  style={{ width: `${30 + ((i * 37) % 60)}%` }}
                />
              ))}
            </div>
          )}
          {error && (
            <div className="p-8 text-center text-sm text-muted-foreground">
              {error}
            </div>
          )}
          {fresh && (
            <CodeView
              content={fresh.content}
              highlight={selLine}
              className="max-h-[calc(100svh-15rem)] py-3"
            />
          )}
        </Card>
        {active && (
          <SidePanel
            className="w-[300px] 2xl:w-[340px]"
            inlineClassName="overflow-hidden rounded-xl border bg-card"
          >
            <PanelHeader
              className="border-b border-border/60"
              right={
                <span className="font-mono text-xs text-muted-foreground tabular-nums">
                  {fresh ? symbols.length : ""}
                </span>
              }
            >
              <ListTreeIcon className="size-4 text-muted-foreground" /> Outline
            </PanelHeader>
            <Outline
              symbols={fresh ? symbols : null}
              selected={selLine?.from ?? null}
              onPick={(s) =>
                setPicked({ key: urlKey, from: s.line, to: s.end_line })
              }
            />
          </SidePanel>
        )}
      </div>
    </div>
  )
}

const OUTLINE_ROW = 32

/** The file's symbols, windowed: generated schemas have tens of thousands. */
function Outline({
  symbols,
  selected,
  onPick,
}: {
  symbols: CodeSymbol[] | null
  selected: number | null
  onPick: (s: CodeSymbol) => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const list = symbols ?? []
  const { start, end, total, offset } = useVirtual(
    box,
    list.length,
    OUTLINE_ROW,
    20
  )
  return (
    <div
      ref={box}
      className="gm-scroll min-h-0 flex-1 overflow-auto p-1.5 max-xl:max-h-96"
    >
      {symbols && list.length === 0 && (
        <div className="p-3 text-sm text-muted-foreground">
          No symbols in this file.
        </div>
      )}
      <div className="relative" style={{ height: total }}>
        <div className="absolute inset-x-0" style={{ top: offset }}>
          {list.slice(start, end).map((s) => (
            <Pressable
              key={s.id}
              onClick={() => onPick(s)}
              style={{ height: OUTLINE_ROW }}
              className={cn(
                "flex w-full items-center gap-2 rounded-md px-2 text-left transition-colors hover:bg-muted",
                selected === s.line && "bg-muted",
                s.container && "pl-5"
              )}
            >
              <KindBadge kind={s.kind} className="w-14 justify-center" />
              <span className="min-w-0 flex-1 truncate font-mono text-[12.5px]">
                {s.name}
              </span>
              <span className="font-mono text-[11px] text-muted-foreground">
                {s.line}
              </span>
            </Pressable>
          ))}
        </div>
      </div>
    </div>
  )
}

function FanBar({ v, max }: { v: number; max: number }) {
  return (
    <span className="inline-flex items-center justify-end gap-2">
      <span className="hidden h-1.5 w-16 overflow-hidden rounded-full bg-muted md:inline-block">
        <span
          className="block h-full rounded-full bg-foreground/60"
          style={{ width: `${(v / max) * 100}%` }}
        />
      </span>
      {v}
    </span>
  )
}

export function FilesTab({ active = true }: { active?: boolean }) {
  const [params] = useSearchParams()
  const navigate = useNavigate()
  const file = params.get("file")
  const line = params.get("line")
  const codeVersion = useHub((s) => s.codeVersion)
  const hideTests = usePrefs((s) => s.hideTests)
  const { data, error, loading } = useApi(
    () => api.codeFiles(!hideTests),
    [codeVersion, hideTests]
  )
  const [filter, setFilter] = useState("")
  const [sort, setSort] = useState<Sort>({ key: "fan_in", desc: true })

  const rows = useMemo(() => {
    const f = filter.toLowerCase()
    const list = (data ?? []).filter((r) => r.path.toLowerCase().includes(f))
    return list.sort((a, b) => {
      const av = a[sort.key]
      const bv = b[sort.key]
      const c =
        typeof av === "string"
          ? av.localeCompare(bv as string)
          : av - (bv as number)
      return sort.desc ? -c : c
    })
  }, [data, filter, sort])
  const maxFan = useMemo(
    () => (data ?? []).reduce((m, d) => Math.max(m, d.fan_in), 1),
    [data]
  )
  // Monorepos have tens of thousands of files: render a page at a time and grow as the end
  // scrolls into view, so the DOM (and every tab switch) stays small.
  const [limit, setLimit] = useState(PAGE)
  const [resetKey, setResetKey] = useState("")
  const key = `${filter}|${sort.key}|${sort.desc}`
  if (key !== resetKey) {
    setResetKey(key)
    setLimit(PAGE)
  }
  const sentinel = useRef<HTMLDivElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const more = rows.length > limit
  useEffect(() => {
    const el = sentinel.current
    if (!el || !more) return
    const io = new IntersectionObserver(
      (e) => e[0]?.isIntersecting && setLimit((l) => l + PAGE),
      { root: scroller.current, rootMargin: "800px" }
    )
    io.observe(el)
    return () => io.disconnect()
  }, [more, limit])

  if (file)
    return (
      <FileViewer
        path={file}
        line={line ? Number(line) : null}
        active={active}
      />
    )

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <div className="relative max-w-md">
        <SearchIcon className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder="Filter files…"
          className="pl-9 font-mono"
        />
      </div>
      {error && !data ? (
        <EmptyState icon={FileCode2Icon} title="Couldn't load files">
          {error}
        </EmptyState>
      ) : (
        <Card
          ref={scroller}
          className="gm-scroll min-h-0 flex-1 overflow-auto py-0"
        >
          <Table containerClassName="overflow-visible">
            <TableHeader className="sticky top-0 z-10 bg-card">
              <TableRow>
                <Th sort={sort} onSort={setSort} k="path">
                  Path
                </Th>
                <TableHead>Lang</TableHead>
                <Th sort={sort} onSort={setSort} k="symbols" right>
                  Symbols
                </Th>
                <Th sort={sort} onSort={setSort} k="lines" right>
                  Lines
                </Th>
                <Th sort={sort} onSort={setSort} k="fan_in" right>
                  Fan-in
                </Th>
                <Th sort={sort} onSort={setSort} k="fan_out" right>
                  Fan-out
                </Th>
              </TableRow>
            </TableHeader>
            <TableBody>
              {loading &&
                !data &&
                Array.from({ length: 10 }).map((_, i) => (
                  <TableRow key={i}>
                    <TableCell colSpan={6} className="px-4">
                      <Skeleton className="h-5" />
                    </TableCell>
                  </TableRow>
                ))}
              {rows.slice(0, limit).map((r) => (
                <TableRow
                  key={r.path}
                  className="cursor-pointer"
                  onClick={() => navigate(fileHref(r.path))}
                >
                  <TableCell className="max-w-0 truncate pl-4 font-mono text-[13px]">
                    <Link to={fileHref(r.path)} className="hover:text-primary">
                      <span className="text-muted-foreground">
                        {dirname(r.path) && dirname(r.path) + "/"}
                      </span>
                      {basename(r.path)}
                    </Link>
                  </TableCell>
                  <TableCell>
                    <LangDot lang={r.lang} withLabel />
                  </TableCell>
                  <TableCell className="text-right font-mono tabular-nums">
                    {num(r.symbols)}
                  </TableCell>
                  <TableCell className="text-right font-mono tabular-nums">
                    {num(r.lines)}
                  </TableCell>
                  <TableCell className="text-right font-mono tabular-nums">
                    <FanBar v={r.fan_in} max={maxFan} />
                  </TableCell>
                  <TableCell className="pr-4 text-right font-mono tabular-nums">
                    {r.fan_out}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
          {data && (
            <div
              ref={sentinel}
              className="border-t px-4 py-2.5 text-xs text-muted-foreground"
            >
              {more
                ? `Showing ${num(limit)} of ${num(rows.length)} files…`
                : `${num(rows.length)} files`}
            </div>
          )}
        </Card>
      )}
    </div>
  )
}
