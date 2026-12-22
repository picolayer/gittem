import { Link, useSearchParams } from "react-router"
import {
  ArrowRightLeftIcon,
  CircleAlertIcon,
  CopyIcon,
  EyeOffIcon,
  FileTextIcon,
  GitCommitHorizontalIcon,
  GitCompareArrowsIcon,
  HistoryIcon,
  LayersIcon,
  LinkIcon,
  MinusIcon,
  ShieldCheckIcon,
  SplitIcon,
} from "lucide-react"
import type { Finding, McpReport, RulesReport } from "@/api/types"
import { EmptyState, SectionTitle } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { cn } from "@/lib/utils"
import { fileHref } from "@/pages/code/shared"
import { AgentChip } from "./shared"
import { Pressable } from "@/components/ui/pressable"

const FINDING_META: Record<
  Finding["kind"],
  { icon: typeof CircleAlertIcon; label: string }
> = {
  conflict: { icon: GitCompareArrowsIcon, label: "Contradiction" },
  missing: { icon: SplitIcon, label: "Not shared" },
  drift: { icon: ArrowRightLeftIcon, label: "Worded differently" },
  duplicate: { icon: CopyIcon, label: "Duplicate" },
  pointer: { icon: LinkIcon, label: "Pointer" },
  uncovered: { icon: MinusIcon, label: "No instructions" },
  config: { icon: CircleAlertIcon, label: "Config error" },
  stale: { icon: HistoryIcon, label: "Stale" },
  inconsistent: {
    icon: GitCompareArrowsIcon,
    label: "Disagrees with the repo",
  },
  bloat: { icon: LayersIcon, label: "Too much context" },
  silent: { icon: EyeOffIcon, label: "Never reaches the agent" },
  hooks: { icon: GitCommitHorizontalIcon, label: "Commit hooks" },
}

/** Findings about the context going out of date, versus agents disagreeing with each other. */
export const FRESHNESS: Finding["kind"][] = ["stale", "inconsistent", "bloat"]

/** The kinds each filter shows; "agents" is everything the others don't. */
const FILTER_KINDS: Record<string, Finding["kind"][]> = {
  silent: ["silent", "hooks"],
  stale: ["stale", "bloat"],
  inconsistent: ["inconsistent"],
}

function shown(filter: string, kind: Finding["kind"]): boolean {
  if (filter === "all") return true
  return (
    FILTER_KINDS[filter]?.includes(kind) ??
    !Object.values(FILTER_KINDS).flat().includes(kind)
  )
}

const FINDING_FILTERS = [
  { id: "all", label: "All" },
  { id: "silent", label: "Not working" },
  { id: "stale", label: "Stale" },
  { id: "inconsistent", label: "Disagrees with repo" },
  { id: "agents", label: "Between agents" },
] as const

function FindingCard({ f }: { f: Finding }) {
  const meta = FINDING_META[f.kind]
  const Icon = meta.icon
  return (
    <div
      data-finding={f.kind}
      className="flex gap-3 rounded-xl border bg-card p-4"
    >
      <div
        className={cn(
          "flex size-8 shrink-0 items-center justify-center rounded-lg",
          f.severity === "warning"
            ? "bg-foreground text-background"
            : "bg-muted text-muted-foreground"
        )}
      >
        <Icon className="size-4" />
      </div>
      <div className="flex min-w-0 flex-1 flex-col gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-[11px] font-medium tracking-wide text-muted-foreground uppercase">
            {meta.label}
          </span>
          {f.scope && (
            <Badge variant="outline" className="font-mono text-[10px]">
              {f.scope}/
            </Badge>
          )}
        </div>
        <div className="text-sm font-medium break-words">{f.title}</div>
        <div className="text-[13px] text-muted-foreground">{f.detail}</div>
        {f.missing_for.length > 0 && (
          <div className="flex flex-wrap items-center gap-1">
            <span className="mr-1 text-xs text-muted-foreground">
              {f.kind === "uncovered" ? "Agents" : "Missing for"}
            </span>
            {f.missing_for.map((a) => (
              <AgentChip key={a} id={a} muted />
            ))}
          </div>
        )}
        {f.rules.length > 0 && (
          <ul className="flex flex-col divide-y rounded-lg border">
            {f.rules.slice(0, 12).map((r, i) => (
              <li
                key={`${r.path}:${r.line}:${i}`}
                className="flex items-baseline gap-3 px-3 py-1.5 text-[13px]"
              >
                <span className="min-w-0 flex-1 break-words">{r.text}</span>
                <Link
                  to={fileHref(r.path, r.line)}
                  className="shrink-0 font-mono text-[11px] text-muted-foreground hover:text-foreground"
                >
                  {f.present_in.length === 1 && f.present_in[0] === r.path
                    ? `line ${r.line}`
                    : `${r.path}:${r.line}`}
                </Link>
              </li>
            ))}
            {f.rules.length > 12 && (
              <li className="px-3 py-1.5 text-xs text-muted-foreground">
                +{f.rules.length - 12} more
              </li>
            )}
          </ul>
        )}
      </div>
    </div>
  )
}

export function Findings({
  rules,
  mcp,
}: {
  rules: RulesReport
  mcp: McpReport | null
}) {
  const [params, setParams] = useSearchParams()
  const filter = params.get("show") ?? "all"
  const every = [
    ...rules.findings,
    ...(mcp?.findings ?? []).map((f) => ({ ...f, title: f.title })),
  ]
  const count = (id: string) => every.filter((f) => shown(id, f.kind)).length
  const all = every.filter((f) => shown(filter, f.kind))
  const chips = (
    <div className="flex flex-wrap gap-1.5">
      {FINDING_FILTERS.map((c) => (
        <Pressable
          key={c.id}
          data-filter={c.id}
          onClick={() => {
            const next = new URLSearchParams(params)
            if (c.id === "all") next.delete("show")
            else next.set("show", c.id)
            setParams(next, { replace: true })
          }}
          className={cn(
            "inline-flex h-7 items-center gap-1.5 rounded-full border px-3 text-xs",
            filter === c.id
              ? "bg-foreground text-background"
              : "text-muted-foreground hover:text-foreground"
          )}
        >
          {c.label}
          <span className="font-mono opacity-70">{count(c.id)}</span>
        </Pressable>
      ))}
    </div>
  )
  const warnings = all.filter((f) => f.severity === "warning")
  const infos = all.filter((f) => f.severity !== "warning")
  if (rules.files.length === 0 && !mcp?.files.length) {
    return (
      <EmptyState icon={FileTextIcon} title="No agent instruction files">
        This project has no CLAUDE.md, AGENTS.md, .cursor/rules, Copilot, Gemini
        or other agent files, and no MCP configs.
      </EmptyState>
    )
  }
  if (all.length === 0) {
    return (
      <div className="flex flex-col gap-6">
        {every.length > 0 && chips}
        <EmptyState icon={ShieldCheckIcon} title="Nothing here">
          {filter === "all"
            ? "Every agent gets the same rules and MCP servers, and they match the repo."
            : "No findings of this kind."}
        </EmptyState>
      </div>
    )
  }
  return (
    <div className="flex flex-col gap-6">
      {chips}
      {warnings.length > 0 && (
        <div className="flex flex-col gap-3">
          <SectionTitle>Needs attention · {warnings.length}</SectionTitle>
          <div className="grid gap-3 xl:grid-cols-2">
            {warnings.map((f, i) => (
              <FindingCard key={`w${i}`} f={f} />
            ))}
          </div>
        </div>
      )}
      {infos.length > 0 && (
        <div className="flex flex-col gap-3">
          <SectionTitle>Good to know · {infos.length}</SectionTitle>
          <div className="grid gap-3 xl:grid-cols-2">
            {infos.map((f, i) => (
              <FindingCard key={`i${i}`} f={f} />
            ))}
          </div>
        </div>
      )}
    </div>
  )
}
