import { useMemo, useState } from "react"
import { Link } from "react-router"
import { Loader2Icon, SkullIcon } from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import { useApi } from "@/api/use-api"
import { EmptyState, Mono, Stat } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { num } from "@/lib/format"
import { cn } from "@/lib/utils"
import { fileHref } from "./shared"

const PAGE = 100

type View = "symbols" | "files" | "folders"

export function DeadTab({ active }: { active: boolean }) {
  const projectId = useHub(currentProjectId)
  const codeVersion = useHub((s) => s.codeVersion)
  const res = useApi(
    () => (active ? api.deadcode(projectId) : Promise.resolve(null)),
    [projectId, codeVersion, active]
  )
  const [stash, setStash] = useState<typeof res.data>(null)
  if (res.data && res.data !== stash) setStash(res.data)
  const r = res.data ?? stash
  const [q, setQ] = useState("")
  const [view, setView] = useState<View>("symbols")
  const [conf, setConf] = useState<"all" | "high">("all")
  const [n, setN] = useState(PAGE)

  const symbols = useMemo(() => {
    if (!r) return []
    const l = q.toLowerCase()
    return r.symbols.filter(
      (s) =>
        (conf === "all" || s.confidence === "high") &&
        (!l ||
          s.name.toLowerCase().includes(l) ||
          s.path.toLowerCase().includes(l))
    )
  }, [r, q, conf])
  const files = useMemo(
    () =>
      r
        ? r.files.filter(
            (f) => !q || f.path.toLowerCase().includes(q.toLowerCase())
          )
        : [],
    [r, q]
  )

  if (!r)
    return res.error ? (
      <EmptyState icon={SkullIcon} title="Couldn't find dead code">
        {res.error}
      </EmptyState>
    ) : (
      <div className="flex items-center gap-2 text-sm text-muted-foreground">
        <Loader2Icon className="size-4 animate-spin" /> Looking for code nothing
        uses…
      </div>
    )

  const high = r.symbols.filter((s) => s.confidence === "high").length
  return (
    <div className="flex min-h-0 flex-col gap-4">
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Unused symbols"
          icon={SkullIcon}
          value={num(r.symbols_total)}
          hint={`${num(r.symbol_lines)} lines · ${num(high)} high confidence`}
        />
        <Stat
          label="Unused files"
          value={num(r.files.length)}
          hint={`${num(r.file_lines)} lines nothing imports`}
        />
        <Stat
          label="Removable"
          value={`${num(r.symbol_lines + r.file_lines)} lines`}
          hint="if every finding holds"
        />
        <Stat
          label="Checked"
          value={num(r.checked_symbols)}
          hint={`symbols in ${num(r.duration_ms)} ms`}
        />
      </div>

      <div className="flex flex-wrap items-center gap-2">
        {(["symbols", "files", "folders"] satisfies View[]).map((v) => (
          <Button
            key={v}
            size="sm"
            variant={view === v ? "default" : "outline"}
            onClick={() => {
              setView(v)
              setN(PAGE)
            }}
          >
            {v === "symbols"
              ? "Symbols"
              : v === "files"
                ? "Files"
                : "By folder"}
          </Button>
        ))}
        {view === "symbols" && (
          <Button
            size="sm"
            variant="outline"
            onClick={() => setConf(conf === "all" ? "high" : "all")}
          >
            {conf === "all" ? "All confidence" : "High confidence only"}
          </Button>
        )}
        <Input
          value={q}
          onChange={(e) => {
            setQ(e.target.value)
            setN(PAGE)
          }}
          placeholder="Filter by name or path"
          className="h-8 max-w-xs text-[13px]"
        />
      </div>

      {view === "symbols" &&
        (symbols.length ? (
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {symbols.slice(0, n).map((s) => (
              <li
                key={`${s.path}:${s.line}:${s.name}`}
                className="flex items-baseline gap-3 px-4 py-1.5 text-[13px]"
              >
                <Badge
                  variant={s.confidence === "high" ? "default" : "outline"}
                  className="w-16 shrink-0 justify-center text-[10px]"
                  title={
                    s.confidence === "high"
                      ? "Private, or nothing could reach it by name"
                      : "Public: could still be used by name from outside the repo"
                  }
                >
                  {s.confidence}
                </Badge>
                <Mono className="min-w-0 shrink truncate">{s.name}</Mono>
                <span className="shrink-0 text-xs text-muted-foreground">
                  {s.kind}
                </span>
                <span className="flex-1" />
                <span className="shrink-0 text-xs text-muted-foreground">
                  {num(s.lines)} lines
                </span>
                <Link
                  to={fileHref(s.path, s.line)}
                  className="max-w-[45%] min-w-0 shrink-0 truncate font-mono text-[11px] text-muted-foreground [direction:rtl] hover:text-foreground"
                  title={`${s.path}:${s.line}`}
                >
                  {s.path}:{s.line}
                </Link>
              </li>
            ))}
          </ul>
        ) : (
          <EmptyState icon={SkullIcon} title="Nothing unused">
            Every function, class and method is referenced somewhere
            {q && " (matching)"}.
          </EmptyState>
        ))}

      {view === "files" &&
        (files.length ? (
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {files.slice(0, n).map((f) => (
              <li
                key={f.path}
                className="flex items-baseline gap-3 px-4 py-1.5 text-[13px]"
              >
                <Link
                  to={fileHref(f.path, 1)}
                  className="min-w-0 flex-1 truncate font-mono text-xs hover:underline"
                >
                  {f.path}
                </Link>
                <span className="shrink-0 text-xs text-muted-foreground">
                  {num(f.lines)} lines · {f.symbols} symbols
                </span>
              </li>
            ))}
          </ul>
        ) : (
          <EmptyState icon={SkullIcon} title="No orphan files">
            Every source file is imported or is an entry point.
          </EmptyState>
        ))}

      {view === "folders" && (
        <div className="overflow-x-auto rounded-xl border bg-card">
          <table className="w-full text-[13px]">
            <thead className="text-left text-xs text-muted-foreground">
              <tr className="border-b">
                <th className="px-4 py-2 font-normal">Folder</th>
                <th className="px-3 py-2 text-right font-normal">Symbols</th>
                <th className="px-3 py-2 text-right font-normal">Files</th>
                <th className="px-3 py-2 text-right font-normal">Lines</th>
              </tr>
            </thead>
            <tbody className="divide-y">
              {r.dirs
                .filter(
                  (d) => !q || d.dir.toLowerCase().includes(q.toLowerCase())
                )
                .map((d) => (
                  <tr key={d.dir}>
                    <td className="px-4 py-1.5 font-mono text-xs">{d.dir}</td>
                    <td className="px-3 py-1.5 text-right font-mono">
                      {d.symbols || ""}
                    </td>
                    <td className="px-3 py-1.5 text-right font-mono">
                      {d.files || ""}
                    </td>
                    <td className="px-3 py-1.5 text-right font-mono">
                      {num(d.lines)}
                    </td>
                  </tr>
                ))}
            </tbody>
          </table>
        </div>
      )}

      {((view === "symbols" && n < symbols.length) ||
        (view === "files" && n < files.length)) && (
        <Button
          variant="outline"
          size="sm"
          className={cn("self-start")}
          onClick={() => setN(n + PAGE)}
        >
          Show more
        </Button>
      )}
    </div>
  )
}
