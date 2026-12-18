import { useMemo, useState } from "react"
import { Link, useSearchParams } from "react-router"
import {
  BookOpenIcon,
  CircleAlertIcon,
  CodeXmlIcon,
  EyeOffIcon,
  ListTodoIcon,
  Loader2Icon,
  MessageSquareTextIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type { CommentsReport } from "@/api/types"
import { useApi } from "@/api/use-api"
import {
  EmptyState,
  Mono,
  Page,
  PageHeader,
  RelatedLink,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { num } from "@/lib/format"
import { usePrefs } from "@/lib/prefs"
import { cn } from "@/lib/utils"
import { oneOf } from "@/lib/params"
import { fileHref } from "@/pages/code/shared"

const TABS = [
  "markers",
  "placeholders",
  "commented",
  "suppressions",
  "stale",
  "docs",
  "folders",
] as const
type Tab = (typeof TABS)[number]

const PAGE = 100

function pct(a: number, b: number) {
  if (!b) return "—"
  const v = (a / b) * 100
  return `${v < 10 ? v.toFixed(1) : Math.round(v)}%`
}

function Where({ path, line }: { path: string; line: number }) {
  return (
    <Link
      to={fileHref(path, line)}
      className="block min-w-0 truncate text-left font-mono text-[11px] text-muted-foreground [direction:rtl] hover:text-foreground"
      title={`${path}:${line}`}
    >
      {path}:{line}
    </Link>
  )
}

function Rows({
  children,
  total,
  shown,
  onMore,
}: {
  children: React.ReactNode
  total: number
  shown: number
  onMore: () => void
}) {
  return (
    <div className="flex flex-col gap-2">
      <ul className="flex flex-col divide-y rounded-xl border bg-card">
        {children}
      </ul>
      {shown < total && (
        <Button
          variant="outline"
          size="sm"
          className="self-start"
          onClick={onMore}
        >
          Show more ({num(total - shown)} left)
        </Button>
      )}
    </div>
  )
}

function matches(q: string, ...parts: (string | null | undefined)[]) {
  if (!q) return true
  const l = q.toLowerCase()
  return parts.some((p) => p?.toLowerCase().includes(l))
}

function Body({
  r,
  tab,
  q,
  hideTests,
}: {
  r: CommentsReport
  tab: Tab
  q: string
  hideTests: boolean
}) {
  const [paging, setPaging] = useState({ key: "", n: PAGE })
  const key = `${tab}|${q}|${hideTests}`
  const n = paging.key === key ? paging.n : PAGE
  const more = () => setPaging({ key, n: n + PAGE })
  const keep = (x: { test: boolean }) => !hideTests || !x.test

  if (tab === "markers") {
    const items = r.markers.filter(
      (m) => keep(m) && matches(q, m.kind, m.path, m.text, m.owner, m.issue)
    )
    if (!items.length)
      return <Empty>No TODO, FIXME or HACK comments{q && " match"}.</Empty>
    return (
      <Rows total={items.length} shown={n} onMore={more}>
        {items.slice(0, n).map((m, i) => (
          <li
            key={`${m.path}:${m.line}:${i}`}
            data-row="marker"
            className="flex items-baseline gap-3 px-4 py-2 text-[13px]"
          >
            <Badge
              variant={m.kind === "TODO" ? "outline" : "default"}
              className="w-20 shrink-0 justify-center font-mono text-[10px]"
            >
              {m.kind}
            </Badge>
            <span className="min-w-0 flex-1 break-words">
              {m.text || (
                <span className="text-muted-foreground italic">no text</span>
              )}
            </span>
            {m.owner && (
              <Badge variant="secondary" className="shrink-0 text-[10px]">
                {m.owner}
              </Badge>
            )}
            {m.issue && <Mono className="shrink-0 text-[11px]">{m.issue}</Mono>}
            <span className="max-w-[40%] min-w-0 shrink-0">
              <Where path={m.path} line={m.line} />
            </span>
          </li>
        ))}
      </Rows>
    )
  }
  if (tab === "placeholders") {
    const items = r.placeholders.filter(
      (p) => keep(p) && matches(q, p.path, p.text)
    )
    if (!items.length)
      return (
        <Empty>
          No placeholder comments like “… rest of the code unchanged” or
          “implement later”{q && " match"}.
        </Empty>
      )
    return (
      <Rows total={items.length} shown={n} onMore={more}>
        {items.slice(0, n).map((p, i) => (
          <li
            key={`${p.path}:${p.line}:${i}`}
            className="flex items-baseline gap-3 px-4 py-2 text-[13px]"
          >
            <span className="min-w-0 flex-1 font-mono text-xs break-words">
              {p.text}
            </span>
            <span className="max-w-[45%] min-w-0 shrink-0">
              <Where path={p.path} line={p.line} />
            </span>
          </li>
        ))}
      </Rows>
    )
  }
  if (tab === "commented") {
    const items = r.commented_out.filter(
      (b) => keep(b) && matches(q, b.path, ...b.preview)
    )
    if (!items.length)
      return <Empty>No commented-out code{q && " matches"}.</Empty>
    return (
      <Rows total={items.length} shown={n} onMore={more}>
        {items.slice(0, n).map((b, i) => (
          <li
            key={`${b.path}:${b.line}:${i}`}
            className="flex flex-col gap-1.5 px-4 py-2.5"
          >
            <div className="flex items-baseline justify-between gap-3">
              <Where path={b.path} line={b.line} />
              <span className="shrink-0 text-xs text-muted-foreground">
                {num(b.lines)} lines
              </span>
            </div>
            <pre className="overflow-hidden rounded-md bg-muted/50 px-3 py-2 font-mono text-[11px] leading-relaxed text-muted-foreground">
              {b.preview.join("\n")}
              {b.lines > b.preview.length && "\n…"}
            </pre>
          </li>
        ))}
      </Rows>
    )
  }
  if (tab === "suppressions") {
    const items = r.suppressions.filter(
      (s) => keep(s) && matches(q, s.kind, s.path, s.text, ...s.rules)
    )
    return (
      <div className="flex flex-col gap-6">
        <div className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
          {r.suppression_counts.map((k) => (
            <div
              key={k.kind}
              className="flex flex-col gap-2 rounded-xl border bg-card p-4"
            >
              <div className="flex items-baseline justify-between gap-2">
                <Mono className="text-sm">{k.kind}</Mono>
                <span className="font-mono text-lg">{num(k.count)}</span>
              </div>
              {k.rules.length > 0 ? (
                <ul className="flex flex-col gap-0.5 text-xs text-muted-foreground">
                  {k.rules.slice(0, 4).map(([rule, c]) => (
                    <li key={rule} className="flex justify-between gap-2">
                      <span className="truncate font-mono">{rule}</span>
                      <span className="font-mono">{c}</span>
                    </li>
                  ))}
                </ul>
              ) : (
                <span className="text-xs text-muted-foreground">
                  names no rule: switches off every check
                </span>
              )}
            </div>
          ))}
        </div>
        {items.length ? (
          <Rows total={items.length} shown={n} onMore={more}>
            {items.slice(0, n).map((s, i) => (
              <li
                key={`${s.path}:${s.line}:${i}`}
                className="flex items-baseline gap-3 px-4 py-2 text-[13px]"
              >
                <Mono className="w-40 shrink-0 truncate text-[11px]">
                  {s.kind}
                </Mono>
                <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground">
                  {s.rules.length ? s.rules.join(", ") : "everything"}
                </span>
                <span className="max-w-[45%] min-w-0 shrink-0">
                  <Where path={s.path} line={s.line} />
                </span>
              </li>
            ))}
          </Rows>
        ) : (
          <Empty>No lint or type-check suppressions{q && " match"}.</Empty>
        )}
      </div>
    )
  }
  if (tab === "stale") {
    const items = r.stale_refs.filter(
      (s) => keep(s) && matches(q, s.path, s.text)
    )
    if (!items.length)
      return (
        <Empty>No comment names code that's gone{q && " (matching)"}.</Empty>
      )
    return (
      <Rows total={items.length} shown={n} onMore={more}>
        {items.slice(0, n).map((s, i) => {
          const [, name, rest] = s.text.match(/^`([^`]+)` · (.*)$/) ?? [
            "",
            "",
            s.text,
          ]
          return (
            <li
              key={`${s.path}:${s.line}:${i}`}
              className="flex items-baseline gap-3 px-4 py-2 text-[13px]"
            >
              {name && <Mono className="shrink-0 text-xs">{name}</Mono>}
              <span className="min-w-0 flex-1 truncate text-muted-foreground">
                {rest}
              </span>
              <span className="max-w-[40%] min-w-0 shrink-0">
                <Where path={s.path} line={s.line} />
              </span>
            </li>
          )
        })}
      </Rows>
    )
  }
  if (tab === "docs") {
    const items = r.undocumented.filter((u) => matches(q, u.name, u.path))
    return (
      <div className="flex flex-col gap-3">
        <SectionTitle>Most used public code without a doc comment</SectionTitle>
        {items.length ? (
          <Rows total={items.length} shown={n} onMore={more}>
            {items.slice(0, n).map((u, i) => (
              <li
                key={`${u.path}:${u.line}:${i}`}
                className="flex items-baseline gap-3 px-4 py-2 text-[13px]"
              >
                <Mono className="min-w-0 shrink-0 truncate">{u.name}</Mono>
                <span className="text-xs text-muted-foreground">{u.kind}</span>
                <span className="flex-1" />
                {u.used_by > 0 && (
                  <span className="shrink-0 text-xs text-muted-foreground">
                    used by {num(u.used_by)} files
                  </span>
                )}
                <span className="max-w-[45%] min-w-0 shrink-0">
                  <Where path={u.path} line={u.line} />
                </span>
              </li>
            ))}
          </Rows>
        ) : (
          <Empty>Every public function and type has a doc comment.</Empty>
        )}
      </div>
    )
  }
  // folders
  const dirs = r.dirs.filter((d) => matches(q, d.dir))
  return (
    <div className="overflow-x-auto rounded-xl border bg-card">
      <table className="w-full text-[13px]">
        <thead className="text-left text-xs text-muted-foreground">
          <tr className="border-b">
            <th className="px-4 py-2 font-normal">Folder</th>
            <th className="px-3 py-2 text-right font-normal">Files</th>
            <th className="px-3 py-2 text-right font-normal">Code lines</th>
            <th className="px-3 py-2 text-right font-normal">Comments</th>
            <th className="px-3 py-2 text-right font-normal">Documented</th>
            <th className="px-3 py-2 text-right font-normal">Markers</th>
            <th className="px-3 py-2 text-right font-normal">Commented out</th>
            <th className="px-3 py-2 text-right font-normal">Suppressions</th>
          </tr>
        </thead>
        <tbody className="divide-y">
          {dirs.map((d) => (
            <tr key={d.dir}>
              <td className="px-4 py-1.5 font-mono text-xs">{d.dir}</td>
              <td className="px-3 py-1.5 text-right font-mono">
                {num(d.files)}
              </td>
              <td className="px-3 py-1.5 text-right font-mono">
                {num(d.code_lines)}
              </td>
              <td className="px-3 py-1.5 text-right font-mono">
                {pct(d.comment_lines, d.code_lines)}
              </td>
              <td className="px-3 py-1.5 text-right font-mono">
                {pct(d.documented, d.public)}
              </td>
              <td className="px-3 py-1.5 text-right font-mono">
                {d.markers || ""}
              </td>
              <td className="px-3 py-1.5 text-right font-mono">
                {d.commented_out || ""}
              </td>
              <td className="px-3 py-1.5 text-right font-mono">
                {d.suppressions || ""}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

function Empty({ children }: { children: React.ReactNode }) {
  return (
    <EmptyState icon={MessageSquareTextIcon} title="Nothing to review">
      {children}
    </EmptyState>
  )
}

export function CommentsPage() {
  const [params, setParams] = useSearchParams()
  const tab = oneOf(params.get("tab"), TABS, "markers")
  const [q, setQ] = useState("")
  const projectId = useHub(currentProjectId)
  const codeVersion = useHub((s) => s.codeVersion)
  const hideTests = usePrefs((s) => s.hideTests)
  const setHideTests = usePrefs((s) => s.setHideTests)
  const res = useApi(() => api.comments(projectId), [projectId, codeVersion])
  const r =
    res.data && res.data.project === (projectId ?? res.data.project)
      ? res.data
      : null

  const t = useMemo(() => {
    if (!r) return null
    if (hideTests) return { ...r.without_tests }
    return {
      files: r.files,
      code_lines: r.code_lines,
      comment_lines: r.comment_lines,
      markers: Object.values(r.marker_counts).reduce((a, b) => a + b, 0),
      placeholders: r.placeholders.length,
      commented_out: r.commented_out_total,
      suppressions: r.suppressions_total,
      stale_refs: r.stale_refs_total,
      public: r.public,
      documented: r.documented,
    }
  }, [r, hideTests])

  const tabs: { id: Tab; label: string; count?: number }[] = [
    { id: "markers", label: "TODO / FIXME", count: t?.markers },
    { id: "placeholders", label: "Placeholders", count: t?.placeholders },
    { id: "commented", label: "Commented-out code", count: t?.commented_out },
    { id: "suppressions", label: "Suppressions", count: t?.suppressions },
    { id: "stale", label: "Outdated names", count: t?.stale_refs },
    { id: "docs", label: "Undocumented" },
    { id: "folders", label: "By folder" },
  ]

  return (
    <Page>
      <PageHeader
        title="Comments"
        actions={
          <>
            <RelatedLink to="/dead-code">Dead code</RelatedLink>
            <Label className="flex cursor-pointer items-center gap-2 rounded-md border px-2.5 py-1.5 text-xs font-normal text-foreground">
              <Switch
                size="sm"
                checked={hideTests}
                onCheckedChange={(v) => setHideTests(v)}
              />
              Hide test files
            </Label>
          </>
        }
      />

      {res.error && !r && (
        <EmptyState icon={CircleAlertIcon} title="Couldn't analyze comments">
          {res.error}
        </EmptyState>
      )}

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-5">
        <Stat
          label="Comment density"
          icon={MessageSquareTextIcon}
          value={t ? pct(t.comment_lines, t.code_lines) : "—"}
          hint={
            t
              ? `${num(t.comment_lines)} comment lines per ${num(t.code_lines)} of code`
              : "—"
          }
        />
        <Stat
          label="Public code documented"
          icon={BookOpenIcon}
          value={t ? pct(t.documented, t.public) : "—"}
          hint={t ? `${num(t.documented)} of ${num(t.public)}` : "—"}
        />
        <Stat
          label="TODO / FIXME"
          icon={ListTodoIcon}
          value={t ? num(t.markers) : "—"}
          hint={
            r
              ? Object.entries(r.marker_counts)
                  .map(([k, v]) => `${v} ${k}`)
                  .join(" · ") || "none"
              : "—"
          }
        />
        <Stat
          label="Left unfinished"
          icon={CodeXmlIcon}
          tone={t && t.placeholders > 0 ? "warning" : "default"}
          value={t ? num(t.placeholders + t.commented_out) : "—"}
          hint={
            t
              ? `${t.placeholders} placeholder${t.placeholders === 1 ? "" : "s"} · ${t.commented_out} commented-out blocks`
              : "—"
          }
        />
        <Stat
          label="Suppressions"
          icon={EyeOffIcon}
          value={t ? num(t.suppressions) : "—"}
          hint="eslint-disable, noqa, ts-ignore…"
        />
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3">
        <Tabs
          value={tab}
          onValueChange={(v) => {
            const next = new URLSearchParams(params)
            next.set("tab", String(v))
            setParams(next, { replace: true })
          }}
        >
          <TabsList>
            {tabs.map((x) => (
              <TabsTrigger key={x.id} value={x.id}>
                {x.label}
                {x.count !== undefined && (
                  <span
                    className={cn(
                      "ml-1 font-mono text-[11px]",
                      x.count ? "text-muted-foreground" : "opacity-40"
                    )}
                  >
                    {num(x.count)}
                  </span>
                )}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <Input
          value={q}
          onChange={(e) => setQ(e.target.value)}
          placeholder="Filter by path or text"
          className="h-8 w-64"
        />
      </div>

      {r ? (
        <Body r={r} tab={tab} q={q} hideTests={hideTests} />
      ) : (
        !res.error && (
          <div className="flex items-center gap-2 text-sm text-muted-foreground">
            <Loader2Icon className="size-4 animate-spin" /> Reading comments…
          </div>
        )
      )}
    </Page>
  )
}
