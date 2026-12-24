import { useMemo } from "react"
import { Link, useSearchParams } from "react-router"
import { workHref } from "@/components/app/work"
import {
  BotIcon,
  CircleAlertIcon,
  FlameIcon,
  GitMergeIcon,
  GitPullRequestIcon,
  Loader2Icon,
  RefreshCcwIcon,
  SplitIcon,
  UnlinkIcon,
  type LucideIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type {
  ConflictReport,
  ConflictWork,
  FileOverlap,
  MigrationClash,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import {
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import { Ticks } from "@/components/app/ticks"
import { Badge } from "@/components/ui/badge"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { num, timeAgo } from "@/lib/format"
import { cn } from "@/lib/utils"
import { oneOf } from "@/lib/params"
import { fileHref } from "@/pages/code/shared"
import { Pressable } from "@/components/ui/pressable"

const TABS = ["likely", "breaks", "rebase", "hotspots", "work"] as const
type Tab = (typeof TABS)[number]

const KIND_LABEL: Record<FileOverlap["kind"], string> = {
  lines: "same lines",
  added: "both add",
  whole: "can't merge",
  rebase: "rebase first",
  file: "same file",
}

function WorkChip({ w }: { w: ConflictWork | undefined }) {
  // "Active" changes by the minute; the report is cached, so read it from the live worktrees.
  const live = useHub((s) => (w ? s.worktrees[w.id]?.active : undefined))
  if (!w) return <span className="text-muted-foreground">gone</span>
  const active = w.kind === "worktree" ? (live ?? false) : w.active
  const Icon: LucideIcon =
    w.kind === "pull_request" ? GitPullRequestIcon : SplitIcon
  return (
    <span className="flex max-w-full min-w-0 items-center gap-1.5">
      <Icon className="size-3.5 shrink-0 text-muted-foreground" />
      <Link
        to={workHref(w)}
        className="min-w-0 truncate hover:underline"
        title={w.kind === "worktree" ? w.id : w.label}
      >
        {w.label}
      </Link>
      {w.agent && (
        <Badge variant="secondary" className="shrink-0 gap-1 text-[10px]">
          <BotIcon className="size-3" />
          {w.agent}
        </Badge>
      )}
      {active && (
        <span
          className="size-1.5 shrink-0 rounded-full bg-success"
          title="Being edited right now"
        />
      )}
    </span>
  )
}

function ranges(f: FileOverlap) {
  if (!f.ranges.length) return null
  const [a0, a1, b0, b1] = f.ranges[0]
  const r = (x: number, y: number) => (x === y ? `${x}` : `${x}–${y}`)
  return `lines ${r(a0, a1)} / ${r(b0, b1)}${f.ranges.length > 1 ? ` +${f.ranges.length - 1}` : ""}`
}

function FileRow({ f }: { f: FileOverlap }) {
  return (
    <li className="flex items-baseline gap-3 text-[12px]">
      <Badge
        variant={
          f.kind === "rebase" || f.kind === "file" ? "outline" : "default"
        }
        className="w-24 shrink-0 justify-center text-[10px]"
      >
        {KIND_LABEL[f.kind]}
      </Badge>
      <Link
        to={fileHref(f.path, f.ranges[0]?.[0] ?? 1)}
        className="min-w-0 flex-1 truncate text-left font-mono text-muted-foreground [direction:rtl] hover:text-foreground"
        title={f.path}
      >
        {f.path}
      </Link>
      {ranges(f) && (
        <span className="shrink-0 font-mono text-[11px] text-muted-foreground">
          {ranges(f)}
        </span>
      )}
    </li>
  )
}

/** What two migrations share, as the end of "… and … each have". */
const FORK_LABEL = {
  parent: "each have a migration after",
  number: "each have a migration numbered",
  late: "has a later migration than the first adds:",
} as const

function MigrationRow({
  c,
  byId,
}: {
  c: MigrationClash
  byId: Map<string, ConflictWork>
}) {
  const sides = c.for_b ? [c.for_a, c.for_b] : [c.for_a]
  return (
    <li className="flex flex-col gap-2 px-4 py-3">
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[13px]">
        <WorkChip w={byId.get(c.a)} />
        <span className="text-muted-foreground">and</span>
        {c.b ? (
          <WorkChip w={byId.get(c.b)} />
        ) : (
          <Mono className="text-[12px]">{c.target}</Mono>
        )}
        <span className="text-muted-foreground">
          {FORK_LABEL[c.for_a.kind]}
        </span>
        <Mono className="text-[12px]">{c.for_a.parent}</Mono>
        <Badge variant="outline" className="shrink-0 text-[10px]">
          {c.for_a.tool}
        </Badge>
      </div>
      <p className="text-xs text-muted-foreground">
        Git merges both, and the deploy fails on the second.{" "}
        {c.b
          ? "Whichever merges second makes its change:"
          : "Once this work has the target's migration:"}
      </p>
      <ul className="flex flex-col gap-1 text-[12px]">
        {sides.map((f) => (
          <li key={f.mine} className="min-w-0 break-words">
            <Ticks text={f.fix} />
          </li>
        ))}
      </ul>
    </li>
  )
}

function Body({
  r,
  tab,
  focus,
}: {
  r: ConflictReport
  tab: Tab
  focus: string | null
}) {
  const byId = useMemo(() => new Map(r.work.map((w) => [w.id, w])), [r.work])
  // `?work=` (from a worktree or PR badge) narrows the lists to that piece of work.
  const overlaps = focus
    ? r.overlaps.filter((o) => o.a === focus || o.b === focus)
    : r.overlaps

  if (tab === "likely") {
    const high = overlaps.filter((o) => o.risk === "high")
    const low = overlaps.filter((o) => o.risk === "low")
    if (!high.length && !low.length)
      return (
        <Empty>No two pieces of in-flight work change the same files.</Empty>
      )
    return (
      <div className="flex flex-col gap-6">
        {high.length > 0 ? (
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {high.map((o) => (
              <li
                key={`${o.a}|${o.b}`}
                className="flex flex-col gap-2 px-4 py-3"
              >
                <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-[13px]">
                  <WorkChip w={byId.get(o.a)} />
                  <span className="text-muted-foreground">and</span>
                  <WorkChip w={byId.get(o.b)} />
                </div>
                <ul className="flex flex-col gap-1">
                  {o.files.slice(0, 8).map((f) => (
                    <FileRow key={f.path} f={f} />
                  ))}
                  {o.files.length > 8 && (
                    <li className="text-xs text-muted-foreground">
                      {o.files.length - 8} more files
                    </li>
                  )}
                </ul>
              </li>
            ))}
          </ul>
        ) : (
          <Empty>
            Nothing changes the same lines. {low.length} pairs touch the same
            files in different places, which git merges on its own.
          </Empty>
        )}
        {low.length > 0 && high.length > 0 && (
          <p className="text-xs text-muted-foreground">
            {num(low.length)} more pairs touch the same files in different
            places; git merges those on its own.
          </p>
        )}
      </div>
    )
  }
  if (tab === "breaks") {
    const items = (r.breaks ?? []).filter(
      (b) => !focus || b.removes === focus || b.user === focus
    )
    const twins = (r.twins ?? []).filter(
      (t) => !focus || t.a === focus || t.b === focus
    )
    const migrations = (r.migrations ?? []).filter(
      (c) => !focus || c.a === focus || c.b === focus
    )
    if (!items.length && !twins.length && !migrations.length)
      return (
        <Empty>
          No work removes a function, class or constant that other work starts
          using, adds one that other work adds too, or adds a database migration
          where another goes.
        </Empty>
      )
    return (
      <ul className="flex flex-col divide-y rounded-xl border bg-card">
        {migrations.map((c) => (
          <MigrationRow
            key={`migration|${c.a}|${c.b}|${c.for_a.mine}`}
            c={c}
            byId={byId}
          />
        ))}
        {twins.map((t) => (
          <li
            key={`twin|${t.a}|${t.b}|${t.name}`}
            className="flex flex-col gap-2 px-4 py-3"
          >
            <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[13px]">
              <WorkChip w={byId.get(t.a)} />
              <span className="text-muted-foreground">and</span>
              <WorkChip w={byId.get(t.b)} />
              <span className="text-muted-foreground">both add</span>
              <Mono className="text-[12px]">{t.name}</Mono>
            </div>
            <div className="flex min-w-0 flex-wrap gap-x-4 gap-y-1 text-[12px] text-muted-foreground">
              {[t.a_at, t.b_at].map((at) => {
                const [path, line] = splitAt(at)
                return (
                  <span key={at} className="min-w-0 truncate">
                    at{" "}
                    <Link
                      to={fileHref(path, line)}
                      className="font-mono hover:text-foreground"
                    >
                      {at}
                    </Link>
                  </span>
                )
              })}
            </div>
            <p className="text-xs text-muted-foreground">
              Whichever merges second defines it twice, or keeps a second copy
              of one helper. Use one, and agree which.
            </p>
          </li>
        ))}
        {items.map((b) => {
          const [path, line] = splitAt(b.used_at)
          return (
            <li
              key={`${b.removes}|${b.user}|${b.name}`}
              className="flex flex-col gap-2 px-4 py-3"
            >
              <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[13px]">
                <WorkChip w={byId.get(b.removes)} />
                <span className="text-muted-foreground">removes</span>
                <Mono className="text-[12px]">{b.name}</Mono>
                <span className="text-muted-foreground">and</span>
                <WorkChip w={byId.get(b.user)} />
                <span className="text-muted-foreground">starts using it</span>
              </div>
              <div className="flex min-w-0 flex-wrap gap-x-4 gap-y-1 text-[12px] text-muted-foreground">
                <span className="min-w-0 truncate">
                  defined in{" "}
                  <Link
                    to={fileHref(b.defined_in, 1)}
                    className="font-mono hover:text-foreground"
                  >
                    {b.defined_in}
                  </Link>
                </span>
                <span className="min-w-0 truncate">
                  used at{" "}
                  <Link
                    to={fileHref(path, line)}
                    className="font-mono hover:text-foreground"
                  >
                    {b.used_at}
                  </Link>
                </span>
              </div>
              <p className="text-xs text-muted-foreground">
                Both merge cleanly, and whichever merges second won't build.
                Agree who changes first, or keep the name until both are in.
              </p>
            </li>
          )
        })}
      </ul>
    )
  }
  if (tab === "rebase") {
    const items = r.work.filter(
      (w) => w.base_conflicts.length > 0 && (!focus || w.id === focus)
    )
    if (!items.length)
      return (
        <Empty>
          No work conflicts with what has landed on its target since it started.
        </Empty>
      )
    return (
      <ul className="flex flex-col divide-y rounded-xl border bg-card">
        {items.map((w) => (
          <li key={w.id} className="flex flex-col gap-2 px-4 py-3">
            <div className="flex min-w-0 items-center gap-3 text-[13px]">
              <WorkChip w={w} />
              <span className="flex-1" />
              <span className="shrink-0 text-xs text-muted-foreground">
                onto <Mono className="text-[11px]">{w.target}</Mono>
                {w.behind > 0 && ` · ${num(w.behind)} behind`}
              </span>
            </div>
            <ul className="flex flex-col gap-1">
              {w.base_conflicts.slice(0, 8).map((p) => (
                <li key={p} className="min-w-0">
                  <Link
                    to={fileHref(p, 1)}
                    className="block truncate text-left font-mono text-[12px] text-muted-foreground [direction:rtl] hover:text-foreground"
                  >
                    {p}
                  </Link>
                </li>
              ))}
              {w.base_conflicts.length > 8 && (
                <li className="text-xs text-muted-foreground">
                  {w.base_conflicts.length - 8} more files
                </li>
              )}
            </ul>
          </li>
        ))}
      </ul>
    )
  }
  if (tab === "hotspots") {
    const regenerated = r.regenerated ?? []
    if (!r.hotspots.length && !regenerated.length)
      return (
        <Empty>No file is being changed by three or more pieces of work.</Empty>
      )
    return (
      <div className="flex flex-col gap-5">
        {r.hotspots.length > 0 && (
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {r.hotspots.map((h) => (
              <li key={h.path} className="flex flex-col gap-1.5 px-4 py-3">
                <div className="flex min-w-0 items-baseline gap-3">
                  <Link
                    to={fileHref(h.path, 1)}
                    className="min-w-0 truncate font-mono text-[13px] hover:underline"
                  >
                    {h.path}
                  </Link>
                  <Badge variant="outline" className="shrink-0 text-[10px]">
                    {h.kind}
                  </Badge>
                  <span className="flex-1" />
                  <span className="shrink-0 text-xs text-muted-foreground">
                    {h.work.length} pieces of work
                  </span>
                </div>
                <p className="text-xs text-muted-foreground">{h.advice}</p>
              </li>
            ))}
          </ul>
        )}
        {regenerated.length > 0 && (
          <div className="flex flex-col gap-2">
            <SectionTitle>
              Regenerated on merge · {regenerated.length}
            </SectionTitle>
            <p className="text-xs text-muted-foreground">
              Several pieces of work change these. Git keeps one side and gm
              generate writes them again from the merged inputs, so they
              aren&apos;t conflicts.
            </p>
            <ul className="flex flex-col divide-y rounded-xl border bg-card">
              {regenerated.map((g) => (
                <li
                  key={g.path}
                  className="flex min-w-0 items-baseline gap-3 px-4 py-2.5"
                >
                  <Link
                    to={fileHref(g.path, 1)}
                    className="min-w-0 truncate font-mono text-[13px] hover:underline"
                  >
                    {g.path}
                  </Link>
                  <span className="text-xs text-muted-foreground">
                    {g.generator}
                  </span>
                  <span className="ml-auto shrink-0 text-xs text-muted-foreground">
                    {g.work.length} pieces of work
                  </span>
                </li>
              ))}
            </ul>
          </div>
        )}
      </div>
    )
  }
  return (
    <div className="overflow-x-auto rounded-xl border bg-card">
      <table className="w-full text-[13px]">
        <thead className="text-left text-xs text-muted-foreground">
          <tr className="border-b">
            <th className="px-4 py-2 font-normal">Work</th>
            <th className="px-3 py-2 font-normal whitespace-nowrap">
              Merges into
            </th>
            <th className="px-3 py-2 text-right font-normal">Files</th>
            <th className="px-3 py-2 text-right font-normal">Behind</th>
            <th className="px-4 py-2 text-right font-normal whitespace-nowrap">
              Rebase conflicts
            </th>
          </tr>
        </thead>
        <tbody className="divide-y">
          {r.work.map((w) => (
            <tr key={w.id}>
              {/* Work takes the free width; the other columns size to their content. */}
              <td className="w-full max-w-0 px-4 py-2">
                <WorkChip w={w} />
              </td>
              <td
                className="max-w-56 truncate px-3 py-2 font-mono text-xs whitespace-nowrap text-muted-foreground"
                title={w.target}
              >
                {w.target.replace(/^origin\//, "")}
              </td>
              <td className="px-3 py-2 text-right font-mono">
                {w.mass_change ? (
                  <span title="Too many files to compare line by line">
                    {num(w.files)}*
                  </span>
                ) : (
                  num(w.files)
                )}
              </td>
              <td className="px-3 py-2 text-right font-mono text-muted-foreground">
                {w.behind || ""}
              </td>
              <td
                className={cn(
                  "px-4 py-2 text-right font-mono",
                  w.base_conflicts.length > 0 && "text-destructive"
                )}
              >
                {w.base_conflicts.length || ""}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

/** `path:line` → [path, line]. */
function splitAt(at: string): [string, number] {
  const i = at.lastIndexOf(":")
  const n = Number(at.slice(i + 1))
  return i > 0 && Number.isFinite(n) ? [at.slice(0, i), n] : [at, 1]
}

function Empty({ children }: { children: React.ReactNode }) {
  return (
    <EmptyState icon={GitMergeIcon} title="All clear">
      {children}
    </EmptyState>
  )
}

export function ConflictsPage() {
  const [params, setParams] = useSearchParams()
  const tab = oneOf(params.get("tab"), TABS, "likely")
  const focus = params.get("work")
  const projectId = useHub(currentProjectId)
  const version = useHub((s) => s.conflictsVersion)
  const res = useApi(() => api.conflicts(projectId), [projectId, version])
  const r =
    res.data &&
    !res.data.pending &&
    res.data.project === (projectId ?? res.data.project)
      ? res.data
      : null

  const high = r?.overlaps.filter((o) => o.risk === "high").length ?? 0
  const rebase = r?.work.filter((w) => w.base_conflicts.length).length ?? 0
  const prs = r?.work.filter((w) => w.kind === "pull_request").length ?? 0
  const breaks =
    (r?.breaks?.length ?? 0) +
    (r?.twins?.length ?? 0) +
    (r?.migrations?.length ?? 0)

  const tabs: { id: Tab; label: string; count?: number }[] = [
    { id: "likely", label: "Likely conflicts", count: r ? high : undefined },
    { id: "breaks", label: "Breaks", count: r ? breaks : undefined },
    { id: "rebase", label: "Needs a rebase", count: r ? rebase : undefined },
    { id: "hotspots", label: "Hotspots", count: r?.hotspots.length },
    { id: "work", label: "In flight", count: r?.work.length },
  ]

  return (
    <Page>
      <PageHeader title="Conflicts" />

      {res.error && !r && (
        <EmptyState icon={CircleAlertIcon} title="Couldn't compare work">
          {res.error}
        </EmptyState>
      )}

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-5">
        <Stat
          label="In flight"
          icon={SplitIcon}
          value={r ? num(r.work.length) : "—"}
          hint={
            r ? `${r.work.length - prs} worktrees · ${prs} pull requests` : "—"
          }
        />
        <Stat
          label="Likely conflicts"
          icon={GitMergeIcon}
          tone={high > 0 ? "warning" : "default"}
          value={r ? num(high) : "—"}
          hint="pairs changing the same lines"
        />
        <Stat
          label="Breaks"
          icon={UnlinkIcon}
          tone={breaks > 0 ? "warning" : "default"}
          value={r ? num(breaks) : "—"}
          hint="merges cleanly, fails after"
        />
        <Stat
          label="Needs a rebase"
          icon={RefreshCcwIcon}
          tone={rebase > 0 ? "warning" : "default"}
          value={r ? num(rebase) : "—"}
          hint={r ? `target changed the same lines` : "—"}
        />
        <Stat
          label="Hotspots"
          icon={FlameIcon}
          value={r ? num(r.hotspots.length) : "—"}
          hint="files 3+ pieces of work change"
        />
      </div>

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
                <span className="ml-1.5 font-mono text-[11px] text-muted-foreground">
                  {num(x.count)}
                </span>
              )}
            </TabsTrigger>
          ))}
        </TabsList>
      </Tabs>

      {r ? (
        <>
          {focus && (
            <div className="-mt-3 flex items-center gap-2 text-[13px]">
              <span className="text-muted-foreground">Only</span>
              <WorkChip w={r.work.find((w) => w.id === focus)} />
              <Pressable
                onClick={() => {
                  const next = new URLSearchParams(params)
                  next.delete("work")
                  setParams(next, { replace: true })
                }}
                className="rounded-md px-1.5 text-xs text-muted-foreground hover:bg-muted hover:text-foreground"
              >
                Show all
              </Pressable>
            </div>
          )}
          <Body r={r} tab={tab} focus={focus} />
          <SectionTitle className="mt-2">How this works</SectionTitle>
          <p className="max-w-3xl text-xs leading-relaxed text-muted-foreground">
            Every worktree (uncommitted edits included) and open pull request is
            compared with the branch it merges into, line by line, in that
            branch's current numbering. Two changes to the same or touching
            lines conflict; the same edit on both sides doesn't. A break is work
            that stops defining a name (four letters or more, defined once in
            the project) that other work starts using, or two pieces of work
            that each add a definition of one new name in the same folder, or a
            database migration in the same place. Agents are told after their
            edits; they can also ask through the MCP tool <Mono>conflicts</Mono>{" "}
            before they edit, and be woken by a{" "}
            <Link to="/watches" className="underline">
              watch
            </Link>{" "}
            when a new one appears. Compared {timeAgo(r.computed_at)} in{" "}
            {num(r.duration_ms)} ms.
          </p>
        </>
      ) : (
        !res.error && (
          <div className="flex items-center gap-2 text-sm text-muted-foreground">
            <Loader2Icon className="size-4 animate-spin" /> Comparing in-flight
            work…
          </div>
        )
      )}
    </Page>
  )
}
