import { useMemo, useState } from "react"
import { Link, useSearchParams } from "react-router"
import {
  ArrowRightLeftIcon,
  BookCheckIcon,
  CheckIcon,
  ChevronRightIcon,
  CircleAlertIcon,
  CopyIcon,
  FileTextIcon,
  GitCompareArrowsIcon,
  HistoryIcon,
  InfoIcon,
  LayersIcon,
  LinkIcon,
  Loader2Icon,
  MinusIcon,
  PlugIcon,
  RefreshCwIcon,
  ServerIcon,
  ShieldCheckIcon,
  SparklesIcon,
  SplitIcon,
  WandSparklesIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type {
  AgentId,
  Finding,
  McpReport,
  RuleFile,
  RulesReport,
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
import { PreviewBadge, PreviewOnly, SoonButton } from "@/components/app/preview"
import { useShowPreviews } from "@/lib/prefs"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { QualityTab } from "@/pages/agent-rules-quality"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip"
import { duration, num, timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"
import { fileHref } from "@/pages/code/shared"
import { ChecksTab } from "@/pages/agent-checks"

const AGENT_NAMES: Record<AgentId, string> = {
  claude: "Claude Code",
  codex: "Codex",
  cursor: "Cursor",
  copilot: "Copilot",
  gemini: "Gemini CLI",
  windsurf: "Windsurf",
  cline: "Cline",
  continue: "Continue",
  junie: "Junie",
  roo: "Roo Code",
  aider: "Aider",
  opencode: "opencode",
}
const agentName = (id: AgentId) => AGENT_NAMES[id] ?? id

/** A prose rule backed by a machine check in .gittem/checks.yaml. */
function EnforcedBadge({ ids }: { ids: string[] }) {
  if (ids.length === 0) return null
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <span
            data-enforced={ids.join(" ")}
            className="inline-flex h-5 shrink-0 items-center gap-1 rounded-md border border-success/30 bg-success/10 px-1.5 text-[11px] whitespace-nowrap text-success"
          />
        }
      >
        <ShieldCheckIcon className="size-3" /> enforced
      </TooltipTrigger>
      <TooltipContent>
        Checked on every change by {ids.join(", ")}
      </TooltipContent>
    </Tooltip>
  )
}

function AgentChip({ id, muted }: { id: AgentId; muted?: boolean }) {
  return (
    <span
      className={cn(
        "inline-flex h-5 items-center rounded-md border px-1.5 text-[11px] whitespace-nowrap",
        muted
          ? "border-dashed text-muted-foreground"
          : "bg-muted/60 text-foreground/90"
      )}
    >
      {agentName(id)}
    </span>
  )
}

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
}

/** Findings about the context going out of date, versus agents disagreeing with each other. */
const FRESHNESS: Finding["kind"][] = ["stale", "inconsistent", "bloat"]

const FINDING_FILTERS = [
  { id: "all", label: "All" },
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

function Findings({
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
  const count = (id: string) =>
    every.filter((f) =>
      id === "all"
        ? true
        : id === "stale"
          ? f.kind === "stale" || f.kind === "bloat"
          : id === "inconsistent"
            ? f.kind === "inconsistent"
            : !FRESHNESS.includes(f.kind)
    ).length
  const all = every.filter((f) =>
    filter === "all"
      ? true
      : filter === "stale"
        ? f.kind === "stale" || f.kind === "bloat"
        : filter === "inconsistent"
          ? f.kind === "inconsistent"
          : !FRESHNESS.includes(f.kind)
  )
  const chips = (
    <div className="flex flex-wrap gap-1.5">
      {FINDING_FILTERS.map((c) => (
        <button
          key={c.id}
          type="button"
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
        </button>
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

function Coverage({
  rules,
  mcp,
}: {
  rules: RulesReport
  mcp: McpReport | null
}) {
  const cols = rules.files.filter((f) => !f.on_demand)
  const onDemand = rules.files.filter((f) => f.on_demand)
  const mcpCount = (a: AgentId) =>
    mcp?.servers.filter((s) => s.agent === a).length ?? 0
  return (
    <div className="flex flex-col gap-3">
      <SectionTitle>Which files each agent reads</SectionTitle>
      <div className="gm-scroll overflow-x-auto rounded-xl border bg-card">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="sticky left-0 z-10 bg-card">
                Agent
              </TableHead>
              {cols.map((f) => (
                <TableHead
                  key={f.path}
                  className="max-w-36 text-center font-mono text-[11px]"
                  title={f.path}
                >
                  <span className="block truncate">{f.path}</span>
                </TableHead>
              ))}
              {onDemand.length > 0 && (
                <TableHead className="text-center text-[11px]">
                  Commands & skills
                </TableHead>
              )}
              <TableHead className="text-right">Rules</TableHead>
              <TableHead className="text-right">Not shared</TableHead>
              <TableHead className="text-right">MCP servers</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rules.agents.map((a) => (
              <TableRow
                key={a.id}
                className={cn(!a.has_instructions && "text-muted-foreground")}
              >
                <TableCell className="sticky left-0 z-10 bg-card">
                  <div className="flex items-center gap-1.5 font-medium">
                    {a.name}
                    {a.note && (
                      <Tooltip>
                        <TooltipTrigger
                          render={
                            <InfoIcon className="size-3.5 text-muted-foreground" />
                          }
                        />
                        <TooltipContent className="max-w-72">
                          {a.note}
                        </TooltipContent>
                      </Tooltip>
                    )}
                  </div>
                  <div
                    className="max-w-64 truncate text-[11px] text-muted-foreground"
                    title={a.reads}
                  >
                    {a.reads}
                  </div>
                </TableCell>
                {cols.map((f) => (
                  <TableCell key={f.path} className="text-center">
                    {a.files.includes(f.path) ? (
                      <CheckIcon
                        className="mx-auto size-4"
                        aria-label="reads"
                      />
                    ) : (
                      <span className="text-muted-foreground/40">·</span>
                    )}
                  </TableCell>
                ))}
                {onDemand.length > 0 && (
                  <TableCell className="text-center font-mono text-xs tabular-nums">
                    {onDemand.filter((f) => a.files.includes(f.path))
                      .length || (
                      <span className="text-muted-foreground/40">·</span>
                    )}
                  </TableCell>
                )}
                <TableCell className="text-right font-mono tabular-nums">
                  {a.rules || "—"}
                </TableCell>
                <TableCell
                  className={cn(
                    "text-right font-mono tabular-nums",
                    a.missing > 0 && "font-semibold text-foreground"
                  )}
                >
                  {a.has_instructions ? a.missing : "—"}
                </TableCell>
                <TableCell className="text-right font-mono tabular-nums">
                  {mcpCount(a.id) || "—"}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
      <p className="text-xs text-muted-foreground">
        "Not shared" counts rules other agents get that this one doesn't.
        Pointers and @imports are followed, so an AGENTS.md that says "see
        CLAUDE.md" counts the rules it points to.
      </p>
    </div>
  )
}

function FileRow({ f }: { f: RuleFile }) {
  const [open, setOpen] = useState(false)
  return (
    <div className="flex flex-col">
      <button
        onClick={() => setOpen((o) => !o)}
        className="flex items-center gap-3 px-4 py-2.5 text-left transition-colors hover:bg-muted/40"
        aria-expanded={open}
      >
        <ChevronRightIcon
          className={cn(
            "size-3.5 shrink-0 text-muted-foreground transition-transform",
            open && "rotate-90"
          )}
        />
        <FileTextIcon className="size-4 shrink-0 text-muted-foreground" />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="truncate font-mono text-[13px]">{f.path}</span>
            <span className="text-xs text-muted-foreground">
              {f.kind_label}
            </span>
            {f.symlink_to && (
              <Badge variant="outline" className="text-[10px]">
                symlink → {f.symlink_to}
              </Badge>
            )}
            {f.is_pointer && !f.symlink_to && (
              <Badge variant="outline" className="text-[10px]">
                pointer
              </Badge>
            )}
            {f.personal && (
              <Badge variant="outline" className="text-[10px]">
                personal
              </Badge>
            )}
            {f.on_demand && (
              <Badge variant="outline" className="text-[10px]">
                on demand
              </Badge>
            )}
            {f.applies_to && (
              <Badge variant="outline" className="font-mono text-[10px]">
                {f.applies_to}
              </Badge>
            )}
          </div>
          {f.description && (
            <div className="truncate text-xs text-muted-foreground">
              {f.description}
            </div>
          )}
        </div>
        <span className="shrink-0 font-mono text-xs text-muted-foreground tabular-nums">
          {f.rules.length} rules · {f.lines} lines
        </span>
      </button>
      {open && (
        <div className="grid gap-3 border-t bg-muted/20 px-4 py-3 lg:grid-cols-2">
          <div className="flex min-w-0 flex-col gap-1.5">
            <div className="text-xs font-medium text-muted-foreground">
              Extracted rules
            </div>
            {f.rules.length === 0 && (
              <div className="text-xs text-muted-foreground">
                No rule-like lines.
              </div>
            )}
            <ul className="flex flex-col gap-1 text-[13px]">
              {f.rules.map((r) => (
                <li key={r.line} className="flex items-start gap-2">
                  <span className="w-8 shrink-0 text-right font-mono text-[11px] text-muted-foreground tabular-nums">
                    {r.line}
                  </span>
                  <span className="min-w-0 break-words">{r.text}</span>
                  <EnforcedBadge ids={r.enforced_by ?? []} />
                </li>
              ))}
            </ul>
          </div>
          <div className="flex min-w-0 flex-col gap-1.5">
            <div className="text-xs font-medium text-muted-foreground">
              File
            </div>
            <pre className="gm-scroll max-h-80 overflow-auto rounded-lg border bg-background p-3 font-mono text-[12px] leading-relaxed whitespace-pre-wrap">
              {f.content ?? "(too large to show)"}
            </pre>
          </div>
        </div>
      )}
    </div>
  )
}

function FilesByAgent({ rules }: { rules: RulesReport }) {
  if (rules.files.length === 0) {
    return (
      <EmptyState icon={FileTextIcon} title="No agent instruction files">
        No CLAUDE.md, AGENTS.md, .cursor/rules, Copilot or other agent files
        were found in this project.
      </EmptyState>
    )
  }
  const byPath = new Map(rules.files.map((f) => [f.path, f]))
  const groups = rules.agents.filter((a) => a.files.length > 0)
  return (
    <div className="flex flex-col gap-5">
      {groups.map((a) => (
        <div key={a.id} className="flex flex-col gap-2">
          <SectionTitle
            right={
              a.note ? (
                <span className="text-xs text-muted-foreground">{a.note}</span>
              ) : undefined
            }
          >
            {a.name} · {a.files.length} file{a.files.length === 1 ? "" : "s"}
          </SectionTitle>
          <div className="flex flex-col divide-y overflow-hidden rounded-xl border bg-card">
            {a.files.map((p) => {
              const f = byPath.get(p)
              return f ? <FileRow key={p} f={f} /> : null
            })}
          </div>
        </div>
      ))}
    </div>
  )
}

/** Deterministic sample numbers for the rule-effectiveness preview. */
function sample(norm: string): [number, number] {
  let h = 2166136261
  for (let i = 0; i < norm.length; i++)
    h = Math.imul(h ^ norm.charCodeAt(i), 16777619)
  const applied = Math.abs(h) % 48
  const useful =
    applied === 0
      ? 0
      : Math.round(applied * (0.35 + ((Math.abs(h) >> 8) % 60) / 100))
  return [applied, Math.min(useful, applied)]
}

function Unified({ rules }: { rules: RulesReport }) {
  const total = rules.agents.filter((a) => a.has_instructions).length
  const samples = useShowPreviews()
  return (
    <div className="flex flex-col gap-4">
      <PreviewOnly>
        <div className="flex flex-wrap items-start gap-4 rounded-xl border border-dashed p-4">
          <WandSparklesIcon className="mt-0.5 size-5 shrink-0 text-muted-foreground" />
          <div className="min-w-0 flex-1 text-[13px]">
            <div className="flex items-center gap-2 font-medium">
              One source for every agent <PreviewBadge />
            </div>
            <p className="mt-0.5 text-muted-foreground">
              Keep the rules below in <Mono>.gittem/rules</Mono> and generate
              CLAUDE.md, AGENTS.md, GEMINI.md, .cursor/rules and Copilot
              instructions from it on every change, so no agent drifts.
            </p>
          </div>
          <SoonButton
            feature="Unify agent rules into .gittem/rules"
            stage={1}
            size="sm"
          >
            <WandSparklesIcon /> Unify into one source
          </SoonButton>
        </div>
      </PreviewOnly>
      <div className="gm-scroll overflow-x-auto rounded-xl border bg-card">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Rule</TableHead>
              <TableHead>From</TableHead>
              <TableHead className="text-right">Agents</TableHead>
              {samples && (
                <>
                  <TableHead className="text-right">
                    <span className="inline-flex items-center gap-1.5">
                      Applied <PreviewBadge label="sample" />
                    </span>
                  </TableHead>
                  <TableHead className="text-right">
                    <span className="inline-flex items-center gap-1.5">
                      Useful <PreviewBadge label="sample" />
                    </span>
                  </TableHead>
                </>
              )}
            </TableRow>
          </TableHeader>
          <TableBody>
            {rules.unified.length === 0 && (
              <TableRow>
                <TableCell
                  colSpan={samples ? 5 : 3}
                  className="py-8 text-center text-muted-foreground"
                >
                  No rules found.
                </TableCell>
              </TableRow>
            )}
            {rules.unified.map((r, i) => {
              const [applied, useful] = sample(r.norm)
              return (
                <TableRow key={i}>
                  <TableCell className="max-w-[36rem] whitespace-normal">
                    <div className="flex items-start gap-2">
                      <span className="text-[13px] break-words">{r.text}</span>
                      <EnforcedBadge ids={r.enforced_by ?? []} />
                    </div>
                    {r.missing_for.length > 0 && (
                      <div className="mt-1 flex flex-wrap items-center gap-1">
                        <span className="mr-0.5 text-[11px] text-muted-foreground">
                          missing for
                        </span>
                        {r.missing_for.map((a) => (
                          <AgentChip key={a} id={a} muted />
                        ))}
                      </div>
                    )}
                  </TableCell>
                  <TableCell className="align-top font-mono text-[11px] text-muted-foreground">
                    {r.scope && (
                      <div className="text-foreground/70">{r.scope}/</div>
                    )}
                    {r.sources.slice(0, 3).map((s) => (
                      <div key={`${s.path}:${s.line}`}>
                        {s.path}:{s.line}
                      </div>
                    ))}
                    {r.sources.length > 3 && <div>+{r.sources.length - 3}</div>}
                  </TableCell>
                  <TableCell className="text-right align-top font-mono tabular-nums">
                    {r.agents.length}/{total}
                  </TableCell>
                  {samples && (
                    <>
                      <TableCell className="text-right align-top font-mono text-muted-foreground tabular-nums">
                        {applied}
                      </TableCell>
                      <TableCell className="text-right align-top font-mono text-muted-foreground tabular-nums">
                        {useful}
                      </TableCell>
                    </>
                  )}
                </TableRow>
              )
            })}
          </TableBody>
        </Table>
      </div>
      {samples && (
        <p className="text-xs text-muted-foreground">
          Applied / Useful are sample numbers. Planned: count how often each
          rule shaped an agent's action in a session and whether the result was
          kept, so stale rules can be pruned.
        </p>
      )}
    </div>
  )
}

function McpServers({
  mcp,
  error,
}: {
  mcp: McpReport | null
  error: string | null
}) {
  if (!mcp)
    return (
      <EmptyState
        icon={PlugIcon}
        title={error ? "Couldn't read MCP configs" : "Reading MCP configs…"}
      >
        {error}
      </EmptyState>
    )
  const agents = mcp.agents_with_config
  return (
    <div className="flex flex-col gap-4">
      {mcp.files.length === 0 ? (
        <EmptyState icon={PlugIcon} title="No project MCP configs">
          None of .mcp.json, .cursor/mcp.json, .vscode/mcp.json,
          .gemini/settings.json, opencode.json or .codex/config.toml exist in
          this project.
        </EmptyState>
      ) : (
        <>
          <div className="flex flex-wrap gap-2 text-xs">
            {mcp.files.map((f) => (
              <span
                key={f.path}
                className={cn(
                  "flex items-center gap-1.5 rounded-md border px-2 py-1",
                  f.error && "border-destructive/40 text-destructive"
                )}
              >
                <Mono>{f.path}</Mono>
                <span className="text-muted-foreground">
                  {agentName(f.agents[0])} ·{" "}
                  {f.error
                    ? "unreadable"
                    : `${f.servers} server${f.servers === 1 ? "" : "s"}`}
                </span>
              </span>
            ))}
          </div>
          <div className="gm-scroll overflow-x-auto rounded-xl border bg-card">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Server</TableHead>
                  {agents.map((a) => (
                    <TableHead key={a}>{agentName(a)}</TableHead>
                  ))}
                </TableRow>
              </TableHeader>
              <TableBody>
                {mcp.matrix.map((row) => (
                  <TableRow key={row.name}>
                    <TableCell className="align-top">
                      <div className="font-mono text-[13px] font-medium">
                        {row.name}
                      </div>
                      <div className="text-[11px] text-muted-foreground">
                        {row.missing_for.length === 0 && row.variants === 1
                          ? "same for every agent"
                          : [
                              row.missing_for.length
                                ? `missing for ${row.missing_for.length}`
                                : "",
                              row.variants > 1
                                ? `${row.variants} variants`
                                : "",
                            ]
                              .filter(Boolean)
                              .join(" · ")}
                      </div>
                    </TableCell>
                    {agents.map((a) => {
                      const s = mcp.servers.find(
                        (x) => x.name === row.name && x.agent === a
                      )
                      if (!s)
                        return (
                          <TableCell
                            key={a}
                            className="align-top text-xs text-muted-foreground"
                          >
                            <span className="rounded border border-dashed px-1.5 py-0.5">
                              missing
                            </span>
                          </TableCell>
                        )
                      return (
                        <TableCell
                          key={a}
                          className="max-w-72 align-top whitespace-normal"
                        >
                          <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
                            <ServerIcon className="size-3" /> {s.transport}
                            {s.disabled && (
                              <Badge variant="outline" className="text-[10px]">
                                disabled
                              </Badge>
                            )}
                          </div>
                          <div className="font-mono text-[12px] break-all">
                            {s.command ?? s.url}
                          </div>
                          {(s.env_keys.length > 0 ||
                            s.header_keys.length > 0) && (
                            <div className="mt-1 flex flex-wrap gap-1">
                              {[
                                ...s.env_keys.map((k) => `$${k}`),
                                ...s.header_keys.map((k) => `${k}:`),
                              ].map((k) => (
                                <span
                                  key={k}
                                  className="rounded bg-muted px-1 font-mono text-[10px] text-muted-foreground"
                                >
                                  {k}
                                </span>
                              ))}
                            </div>
                          )}
                        </TableCell>
                      )
                    })}
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
          <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <ShieldCheckIcon className="size-3.5" />
            Only variable and header names are shown. Secret values, URL
            credentials and key-like arguments never leave the hub.
          </p>
        </>
      )}
      <PreviewOnly>
        <div className="flex flex-wrap items-start gap-4 rounded-xl border border-dashed p-4">
          <SparklesIcon className="mt-0.5 size-5 shrink-0 text-muted-foreground" />
          <div className="min-w-0 flex-1 text-[13px]">
            <div className="flex items-center gap-2 font-medium">
              Central MCP registry <PreviewBadge />
            </div>
            <p className="mt-0.5 text-muted-foreground">
              Define each server once for the team. Local agents and cloud
              agents get the same servers through gittem, and secrets are
              brokered by the hub instead of copied into every config file.
            </p>
          </div>
          <SoonButton feature="Central MCP registry" stage={2} size="sm">
            <PlugIcon /> Set up registry
          </SoonButton>
        </div>
      </PreviewOnly>
    </div>
  )
}

export function AgentRulesPage() {
  const [params, setParams] = useSearchParams()
  const tab = params.get("tab") ?? "quality"
  const projectId = useHub(currentProjectId)
  const projectName = useHub((s) =>
    projectId ? s.projects[projectId]?.name : null
  )
  const [nonce, setNonce] = useState(0)
  const codeVersion = useHub((s) => s.codeVersion)
  const rules = useApi(
    () => api.rules(projectId),
    [projectId, nonce, codeVersion]
  )
  const mcp = useApi(() => api.mcp(projectId), [projectId, nonce, codeVersion])
  const now = useNow(10000)
  const r =
    rules.data && rules.data.project === (projectId ?? rules.data.project)
      ? rules.data
      : null

  const stats = useMemo(() => {
    if (!r) return null
    const warnings =
      r.findings.filter((f) => f.severity === "warning").length +
      (mcp.data?.findings.filter((f) => f.severity === "warning").length ?? 0)
    return {
      files: r.files.length,
      rules: r.unified.length,
      covered: r.agents.filter((a) => a.has_instructions).length,
      warnings,
      stale: r.findings.filter((f) => FRESHNESS.includes(f.kind)).length,
      servers: mcp.data?.matrix.length ?? 0,
    }
  }, [r, mcp.data])

  return (
    <Page>
      <PageHeader
        icon={BookCheckIcon}
        title="Agent context"
        description={
          <>
            The instructions each coding agent reads
            {projectName ? (
              <>
                {" "}
                in <Mono>{projectName}</Mono>
              </>
            ) : null}
            , compared rule by rule, and the MCP servers each one is configured
            with.
            {r && (
              <>
                {" "}
                Scanned {timeAgo(r.scanned_at, now)} in{" "}
                {duration(r.duration_ms)}.
              </>
            )}
          </>
        }
        actions={
          <Button
            variant="outline"
            onClick={() => setNonce((n) => n + 1)}
            disabled={rules.loading}
          >
            {rules.loading ? (
              <Loader2Icon className="animate-spin" />
            ) : (
              <RefreshCwIcon />
            )}{" "}
            Rescan
          </Button>
        }
      />

      {rules.error && !r && (
        <EmptyState icon={CircleAlertIcon} title="Couldn't scan this project">
          {rules.error}
        </EmptyState>
      )}

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-5">
        <Stat
          label="Instruction files"
          icon={FileTextIcon}
          value={stats ? num(stats.files) : "—"}
          hint="CLAUDE.md, AGENTS.md, rules dirs…"
        />
        <Stat
          label="Distinct rules"
          icon={BookCheckIcon}
          value={stats ? num(stats.rules) : "—"}
          hint={
            r?.checks?.enforced_rules
              ? `${r.checks.enforced_rules} enforced by checks`
              : "near-duplicates merged"
          }
        />
        <Stat
          label="Agents covered"
          icon={CheckIcon}
          value={
            stats ? (
              <>
                {stats.covered}
                <span className="text-base font-normal text-muted-foreground">
                  {" "}
                  / {r?.agents.length}
                </span>
              </>
            ) : (
              "—"
            )
          }
          hint="read at least one file"
        />
        <Stat
          label="Needs attention"
          icon={SplitIcon}
          tone={stats?.warnings ? "warning" : "default"}
          value={stats ? stats.warnings : "—"}
          hint={
            stats
              ? `${stats.stale} stale or out of step with the repo`
              : "stale, inconsistent, conflicting"
          }
        />
        <Stat
          label="MCP servers"
          icon={PlugIcon}
          value={stats ? stats.servers : "—"}
          hint={mcp.data ? `${mcp.data.files.length} config files` : "—"}
        />
      </div>

      <Tabs
        value={tab}
        onValueChange={(v) => setParams({ tab: String(v) }, { replace: true })}
      >
        <TabsList>
          <TabsTrigger value="quality">Quality</TabsTrigger>
          <TabsTrigger value="findings">Findings</TabsTrigger>
          <TabsTrigger value="checks">Checks</TabsTrigger>
          <TabsTrigger value="coverage">Coverage</TabsTrigger>
          <TabsTrigger value="files">Files</TabsTrigger>
          <TabsTrigger value="rules">Unified rules</TabsTrigger>
          <TabsTrigger value="mcp">MCP servers</TabsTrigger>
        </TabsList>
      </Tabs>

      {tab === "checks" ? (
        <ChecksTab projectId={projectId} rules={r} />
      ) : tab === "quality" ? (
        <QualityTab projectId={projectId} />
      ) : !r ? (
        !rules.error && (
          <div className="flex items-center gap-2 text-sm text-muted-foreground">
            <Loader2Icon className="size-4 animate-spin" /> Scanning the
            project…
          </div>
        )
      ) : tab === "coverage" ? (
        <Coverage rules={r} mcp={mcp.data} />
      ) : tab === "files" ? (
        <FilesByAgent rules={r} />
      ) : tab === "rules" ? (
        <Unified rules={r} />
      ) : tab === "mcp" ? (
        <McpServers mcp={mcp.data} error={mcp.error} />
      ) : (
        <Findings rules={r} mcp={mcp.data} />
      )}
    </Page>
  )
}
