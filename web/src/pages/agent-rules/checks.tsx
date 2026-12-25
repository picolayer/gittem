import { useState } from "react"
import {
  BanIcon,
  CheckCircle2Icon,
  ChevronRightIcon,
  CircleAlertIcon,
  CircleDashedIcon,
  ClockIcon,
  CheckIcon,
  CopyIcon,
  FileWarningIcon,
  GitBranchIcon,
  Loader2Icon,
  RefreshCwIcon,
  ShieldCheckIcon,
  TriangleAlertIcon,
  WandSparklesIcon,
  XCircleIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type {
  CheckReport,
  CheckResult,
  ExistingCheck,
  KnownViolations,
  RulesReport,
  SuggestedCheck,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import { CopyBlock } from "@/components/app/copy"
import { EmptyState, Mono, SectionTitle } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { duration, num } from "@/lib/format"
import { useCopy } from "@/lib/copy"
import { cn } from "@/lib/utils"
import { Pressable } from "@/components/ui/pressable"
import { Generators } from "./generated"

const KIND_LABEL: Record<CheckResult["kind"], string> = {
  forbid_pattern: "forbidden pattern",
  require_pattern: "required pattern",
  forbid_import: "import boundary",
  require_file: "required file",
  forbid_file: "forbidden file",
  max_lines: "max lines",
  immutable: "immutable",
  command: "command",
  commit_message: "commit message",
  change_together: "comes with",
  code: "code shape",
  generated: "generated files",
  contract_breaks: "contracts",
  credentials: "credentials",
}

const HOOK = `#!/bin/sh
# .git/hooks/pre-commit (chmod +x): block commits that break an error check
exec gm check --base HEAD`

const MSG_HOOK = `#!/bin/sh
# .git/hooks/commit-msg (chmod +x): block messages that break a commit_message check
exec gm check --message-file "$1"`

const CI = `# CI: everything the branch changes vs main
gm check --base origin/main
# or the whole tree
gm check --all`

function StatusIcon({ c }: { c: CheckResult }) {
  if (c.status === "pass")
    return (
      <CheckCircle2Icon className="size-4 text-success" aria-label="pass" />
    )
  if (c.status === "fail")
    return c.severity === "error" ? (
      <XCircleIcon className="size-4 text-destructive" aria-label="fail" />
    ) : (
      <TriangleAlertIcon className="size-4 text-warning" aria-label="warning" />
    )
  if (c.status === "disabled")
    return (
      <BanIcon className="size-4 text-muted-foreground" aria-label="disabled" />
    )
  if (c.status === "open")
    return (
      <CircleDashedIcon className="size-4 text-warning" aria-label="open" />
    )
  if (c.status === "planned")
    return (
      <ClockIcon
        className="size-4 text-muted-foreground"
        aria-label="planned"
      />
    )
  return (
    <CircleDashedIcon
      className="size-4 text-muted-foreground"
      aria-label="skipped"
    />
  )
}

function params(c: CheckResult): string {
  const p = c.params
  const parts: string[] = []
  if (typeof p.pattern === "string") parts.push(`/${p.pattern}/`)
  if (c.kind === "code") parts.push([p.language].flat().join(", "))
  if (Array.isArray(p.modules))
    parts.push(`no import of ${(p.modules as string[]).join(", ")}`)
  if (Array.isArray(p.dirs))
    parts.push(
      `${(p.dirs as string[]).join(", ")} → ${(p.file as string[]).join(" | ")}`
    )
  if (typeof p.max === "number") parts.push(`≤ ${p.max} lines`)
  if (typeof p.within_lines === "number")
    parts.push(`in first ${p.within_lines} lines`)
  if (Array.isArray(p.require))
    parts.push(`with ${(p.require as string[]).join(" or ")}`)
  if (typeof p.require_section === "string")
    parts.push(`with "${p.require_section}" in the pull request`)
  if (typeof p.run === "string") parts.push(`$ ${p.run}`)
  return parts.join(" · ")
}

function CheckRow({ c }: { c: CheckResult }) {
  const [open, setOpen] = useState(c.status === "fail")
  const idle = c.idle ?? []
  const expandable = c.violations.length > 0 || !!c.note || idle.length > 0
  return (
    <div data-check={c.id} data-status={c.status} className="flex flex-col">
      <Pressable
        onClick={() => expandable && setOpen((o) => !o)}
        className={cn(
          "flex items-start gap-3 px-4 py-2.5 text-left",
          expandable && "transition-colors hover:bg-muted/40"
        )}
        aria-expanded={expandable ? open : undefined}
      >
        <ChevronRightIcon
          className={cn(
            "mt-0.5 size-3.5 shrink-0 text-muted-foreground transition-transform",
            open && "rotate-90",
            !expandable && "invisible"
          )}
        />
        <span className="mt-0.5">
          <StatusIcon c={c} />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[13px] font-medium">{c.description}</span>
            <Badge
              variant="outline"
              className="text-[10px] text-muted-foreground"
            >
              {KIND_LABEL[c.kind]}
            </Badge>
            {c.severity === "warn" && (
              <Badge
                variant="outline"
                className="text-[10px] text-muted-foreground"
              >
                warn
              </Badge>
            )}
            {idle.length > 0 && (
              <Badge variant="outline" className="text-[10px] text-warning">
                {num(idle.length)} unused part{idle.length === 1 ? "" : "s"}
              </Badge>
            )}
          </div>
          <div className="mt-0.5 flex flex-wrap gap-x-3 font-mono text-[11px] text-muted-foreground">
            <span className="text-foreground/70">{c.id}</span>
            <span>{c.paths.join(", ")}</span>
            {c.except.length > 0 && <span>except {c.except.join(", ")}</span>}
            {params(c) && (
              <span className="max-w-[40rem] truncate">{params(c)}</span>
            )}
            {c.source && <span>from {c.source}</span>}
          </div>
        </div>
        <span
          className={cn(
            "shrink-0 font-mono text-xs tabular-nums",
            c.status === "fail"
              ? c.severity === "error"
                ? "text-destructive"
                : "text-warning"
              : "text-muted-foreground"
          )}
        >
          {c.status === "fail"
            ? `${num(c.violation_count)} violation${c.violation_count === 1 ? "" : "s"}`
            : c.status === "pass"
              ? `${num(c.files_checked)} checked`
              : c.status}
          {!!c.known && (
            <span className="text-muted-foreground">
              {" "}
              · {num(c.known)} known
            </span>
          )}
        </span>
      </Pressable>
      {open && (
        <div className="border-t bg-muted/20 px-4 py-2.5 pl-14">
          {c.note && (
            <div className="pb-1.5 text-xs text-muted-foreground">{c.note}</div>
          )}
          {idle.length > 0 && (
            <ul className="flex flex-col gap-0.5 pb-1.5 text-xs text-muted-foreground">
              {idle.slice(0, 20).map((n) => (
                <li key={n}>{n}</li>
              ))}
              {idle.length > 20 && <li>+{num(idle.length - 20)} more</li>}
            </ul>
          )}
          {c.violations.length > 0 && (
            <ul className="flex flex-col divide-y rounded-lg border bg-background">
              {c.violations.map((v, i) => (
                <li
                  key={`${v.path}:${v.line}:${i}`}
                  className="flex flex-col gap-0.5 px-3 py-1.5"
                >
                  <div className="flex flex-wrap items-baseline gap-x-3">
                    <span className="font-mono text-[12px]">
                      {v.path}
                      {v.line != null && (
                        <span className="text-muted-foreground">:{v.line}</span>
                      )}
                    </span>
                    <span className="text-xs text-muted-foreground">
                      {v.message}
                    </span>
                  </div>
                  {v.excerpt && (
                    <code className="truncate font-mono text-[11.5px] text-foreground/80">
                      {v.excerpt}
                    </code>
                  )}
                </li>
              ))}
              {c.violation_count > c.violations.length && (
                <li className="px-3 py-1.5 text-xs text-muted-foreground">
                  +{num(c.violation_count - c.violations.length)} more
                </li>
              )}
            </ul>
          )}
        </div>
      )}
    </div>
  )
}

function Scope({ r }: { r: CheckReport }) {
  if (r.mode === "change" && r.changed_files) {
    return (
      <>
        <GitBranchIcon className="size-3.5" />
        {r.base_sha ? (
          <>
            change vs <Mono>{r.base}</Mono>{" "}
            <Mono className="text-muted-foreground/70">
              {r.base_sha.slice(0, 8)}
            </Mono>
          </>
        ) : (
          "change (no commits yet)"
        )}
        <span>·</span>
        {num(r.changed_files.length)} changed file
        {r.changed_files.length === 1 ? "" : "s"}
      </>
    )
  }
  return <>whole tree · {num(r.files_scanned)} files</>
}

/** The checks the repository runs without gittem, each as a `kind: command` draft. */
function RepositoryChecks({ items }: { items: ExistingCheck[] }) {
  const { copied, copy } = useCopy()
  const all = items.map((e) => e.toml).join("\n")
  return (
    <div data-slot="repository-checks" className="flex flex-col gap-3">
      <SectionTitle
        right={
          <Button size="xs" variant="outline" onClick={() => void copy(all)}>
            {copied ? <CheckIcon /> : <CopyIcon />} Copy as checks.toml
          </Button>
        }
      >
        This repository's own checks · {items.length}
      </SectionTitle>
      <p className="-mt-1 text-xs text-muted-foreground">
        Found in its config files and scripts. Nothing runs them for a change
        yet: pasted into <Mono>.gittem/checks.toml</Mono> as{" "}
        <Mono>command</Mono> checks, <Mono>gm verify</Mono> runs them with CI's
        steps.
      </p>
      <ul className="flex flex-col divide-y rounded-xl border bg-card">
        {items.map((e) => (
          <li
            key={e.run}
            className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-1 px-4 py-2.5"
          >
            <span className="text-sm font-medium">{e.name}</span>
            <Mono className="min-w-0 text-[12px] break-all">{e.run}</Mono>
            {(e.ci || e.from !== e.name) && (
              <span className="ml-auto font-mono text-[11px] text-muted-foreground">
                {[e.from !== e.name && e.from, e.ci && "run by CI"]
                  .filter(Boolean)
                  .join(" · ")}
              </span>
            )}
          </li>
        ))}
      </ul>
    </div>
  )
}

/** How a check's known violations went down, one bar per recorded count. */
function Trend({ k }: { k: KnownViolations }) {
  const max = Math.max(1, ...k.trend.map(([, n]) => n))
  const first = k.trend[0]
  if (k.trend.length < 2 || !first) return null
  return (
    <span className="flex items-end gap-2">
      <span
        role="img"
        aria-label={`From ${first[1]} to ${k.count}`}
        className="flex h-5 items-end gap-0.5"
      >
        {k.trend.map(([at, n]) => (
          <span
            key={at}
            title={`${new Date(at).toLocaleDateString()}: ${n}`}
            style={{ height: `${Math.max(8, (n / max) * 100)}%` }}
            className="w-1.5 rounded-t-[2px] bg-muted-foreground/50"
          />
        ))}
      </span>
      <span className="text-xs text-muted-foreground">
        was {num(first[1])} on {new Date(first[0]).toLocaleDateString()}
      </span>
    </span>
  )
}

/** What broke each rule when it was switched on, and is still to fix. */
function Known({ items }: { items: KnownViolations[] }) {
  return (
    <div data-slot="known-violations" className="flex flex-col gap-3">
      <SectionTitle>Known violations left · {items.length}</SectionTitle>
      <p className="-mt-1 text-xs text-muted-foreground">
        Recorded per file in <Mono>.gittem/known/</Mono>, so the rule fails only
        on new ones. After fixing some, lower the counts with{" "}
        <Mono>gm check --record ID --shrink</Mono>.
      </p>
      <ul className="flex flex-col divide-y rounded-xl border bg-card">
        {items.map((k) => (
          <li key={k.id} className="flex flex-col gap-1.5 px-4 py-2.5">
            <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
              <Mono className="text-[12px]">{k.id}</Mono>
              <span className="text-sm tabular-nums">
                {num(k.count)} in {num(k.files.length)} file
                {k.files.length === 1 ? "" : "s"}
              </span>
              <span className="ml-auto">
                <Trend k={k} />
              </span>
            </div>
            <div className="flex flex-wrap gap-x-4 font-mono text-[11px] text-muted-foreground">
              {k.files.slice(0, 6).map(([path, n]) => (
                <span key={path}>
                  {path} {n}
                </span>
              ))}
              {k.files.length > 6 && (
                <span>+{num(k.files.length - 6)} files</span>
              )}
            </div>
          </li>
        ))}
      </ul>
    </div>
  )
}

function Suggestions({
  items,
  hasFile,
}: {
  items: SuggestedCheck[]
  hasFile: boolean
}) {
  const { copied, copy } = useCopy()
  const all = items.map((s) => s.toml).join("\n")
  return (
    <div className="flex flex-col gap-3">
      <SectionTitle
        right={
          items.length > 1 ? (
            <Button size="xs" variant="outline" onClick={() => void copy(all)}>
              {copied ? <CheckIcon /> : <CopyIcon />} Copy all
            </Button>
          ) : undefined
        }
      >
        Prose rules that could be enforced · {items.length}
      </SectionTitle>
      <p className="-mt-1 text-xs text-muted-foreground">
        Drafted from your agent instruction files. Review the paths, then paste
        under <Mono>checks:</Mono> in <Mono>.gittem/checks.toml</Mono>
        {hasFile ? "" : " (create it)"}. Once a check names the rule in{" "}
        <Mono>source</Mono> or says the same thing, the rule shows as enforced.
      </p>
      <div className="grid gap-3 xl:grid-cols-2">
        {items.map((s) => (
          <div
            key={s.id}
            data-suggestion={s.id}
            className="flex min-w-0 flex-col gap-2 rounded-xl border bg-card p-4"
          >
            <div className="flex flex-wrap items-center gap-2">
              <WandSparklesIcon className="size-3.5 text-muted-foreground" />
              <span className="text-[11px] font-medium tracking-wide text-muted-foreground uppercase">
                {KIND_LABEL[s.kind]}
              </span>
              <Badge
                variant="outline"
                className="text-[10px] text-muted-foreground"
              >
                {s.confidence === "high" ? "direct match" : "review paths"}
              </Badge>
              {s.scope && (
                <Badge variant="outline" className="font-mono text-[10px]">
                  {s.scope}/
                </Badge>
              )}
            </div>
            <div className="text-sm font-medium break-words">{s.rule}</div>
            <div className="font-mono text-[11px] text-muted-foreground">
              {s.sources.map((x) => `${x.path}:${x.line}`).join(", ")}
            </div>
            <div className="text-[12px] text-muted-foreground">{s.explain}</div>
            {s.today && (
              <div className="text-[12px]">
                <span className="font-medium">
                  {num(s.today.violations)} violation
                  {s.today.violations === 1 ? "" : "s"} today.
                </span>{" "}
                <span className="text-muted-foreground">{s.today.advice}</span>
              </div>
            )}
            <CopyBlock text={s.toml.trimEnd()} />
          </div>
        ))}
      </div>
    </div>
  )
}

export function ChecksTab({
  projectId,
  rules,
}: {
  projectId: string | null
  rules: RulesReport | null
}) {
  const [mode, setMode] = useState<"tree" | "change">("tree")
  const [nonce, setNonce] = useState(0)
  const checksVersion = useHub((s) => s.checksVersion)
  const res = useApi(
    () => api.checks({ project: projectId, mode }),
    [projectId, mode, nonce, checksVersion]
  )
  const known = useApi(
    () => api.knownViolations(projectId),
    [projectId, nonce, checksVersion]
  )
  const r =
    res.data && res.data.project === (projectId ?? res.data.project)
      ? res.data
      : null
  const suggestions = rules?.suggested_checks ?? []

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-wrap items-center gap-3">
        <Tabs
          value={mode}
          onValueChange={(v) => setMode(v as "tree" | "change")}
        >
          <TabsList>
            <TabsTrigger value="tree">Whole tree</TabsTrigger>
            <TabsTrigger value="change">This change vs main</TabsTrigger>
          </TabsList>
        </Tabs>
        {r && r.config_found && (
          <div className="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
            <Scope r={r} />
            <span>·</span>
            {duration(r.duration_ms)}
          </div>
        )}
        <Button
          className="ml-auto"
          size="sm"
          variant="outline"
          onClick={() => setNonce((n) => n + 1)}
          disabled={res.loading}
        >
          {res.loading ? (
            <Loader2Icon className="animate-spin" />
          ) : (
            <RefreshCwIcon />
          )}{" "}
          Run checks
        </Button>
      </div>

      {res.error && !r && (
        <EmptyState icon={CircleAlertIcon} title="Couldn't run checks">
          {res.error}
        </EmptyState>
      )}
      {!r && !res.error && (
        <div className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2Icon className="size-4 animate-spin" /> Running checks…
        </div>
      )}

      {r && !r.config_found && r.checks.length === 0 && (
        <EmptyState icon={ShieldCheckIcon} title="No enforced rules yet">
          Agents can skip a sentence in CLAUDE.md; they can't skip a check. Add{" "}
          <Mono>.gittem/checks.toml</Mono> to verify rules like "no console.log
          in src" or "never edit migrations" on every change, by every agent and
          person.
          {suggestions.length > 0 || r.existing?.length
            ? " Start from the drafts below."
            : ""}
        </EmptyState>
      )}

      {r && !r.config_found && !!r.existing?.length && (
        <RepositoryChecks items={r.existing} />
      )}

      {r && r.base_note && (
        <div className="flex items-start gap-2 rounded-lg border border-dashed px-3 py-2 text-xs text-muted-foreground">
          <CircleAlertIcon className="mt-px size-3.5 shrink-0" /> {r.base_note}
        </div>
      )}

      {r && r.parse_errors.length > 0 && (
        <div
          data-slot="check-errors"
          className="flex flex-col gap-1.5 rounded-xl border border-destructive/40 bg-destructive/5 p-4"
        >
          <div className="flex items-center gap-2 text-sm font-medium text-destructive">
            <FileWarningIcon className="size-4" /> {r.parse_errors.length}{" "}
            problem{r.parse_errors.length === 1 ? "" : "s"} in{" "}
            <Mono>{r.config_path}</Mono>
          </div>
          <ul className="flex flex-col gap-1 font-mono text-[12px]">
            {r.parse_errors.map((e, i) => (
              <li key={i}>
                <span className="text-muted-foreground">
                  {r.config_path}
                  {e.line != null ? `:${e.line}` : ""}
                </span>{" "}
                {e.message}
              </li>
            ))}
          </ul>
        </div>
      )}

      {r && (r.config_found || r.checks.length > 0) && (
        <div className="flex flex-col gap-3">
          <SectionTitle
            right={
              <span className="flex items-center gap-3 font-mono text-xs tabular-nums">
                <span className="text-success">{r.summary.passed} pass</span>
                {r.summary.errors > 0 && (
                  <span className="text-destructive">
                    {r.summary.errors} failing
                  </span>
                )}
                {r.summary.warnings > 0 && (
                  <span className="text-warning">
                    {r.summary.warnings} warn
                  </span>
                )}
                {r.summary.skipped > 0 && (
                  <span className="text-muted-foreground">
                    {r.summary.skipped} skipped
                  </span>
                )}
              </span>
            }
          >
            Enforced rules · {r.checks.length}
          </SectionTitle>
          {r.checks.length === 0 ? (
            <div className="rounded-xl border border-dashed px-4 py-6 text-center text-sm text-muted-foreground">
              <Mono>{r.config_path}</Mono> has no valid checks.
            </div>
          ) : (
            <div className="flex flex-col divide-y overflow-hidden rounded-xl border bg-card">
              {r.checks.map((c) => (
                <CheckRow key={c.id} c={c} />
              ))}
            </div>
          )}
          {r.mode === "change" &&
            r.changed_files &&
            r.changed_files.length === 0 && (
              <p className="text-xs text-muted-foreground">
                No files changed vs the base, so only immutable-path and commit
                message checks had anything to look at.
              </p>
            )}
        </div>
      )}

      {!!r?.notes?.length && (
        <ul className="text-xs text-muted-foreground">
          {r.notes.map((n) => (
            <li key={n}>{n}</li>
          ))}
        </ul>
      )}

      <Generators projectId={projectId} nonce={nonce} />

      {!!known.data?.known.length && <Known items={known.data.known} />}

      {suggestions.length > 0 && (
        <Suggestions items={suggestions} hasFile={!!r?.config_found} />
      )}

      <div className="grid gap-3 lg:grid-cols-2">
        <CopyBlock label="Git hook" text={HOOK} />
        <CopyBlock label="Commit message hook" text={MSG_HOOK} />
        <CopyBlock label="CI" text={CI} />
      </div>
      <p className="-mt-2 text-xs text-muted-foreground">
        <Mono>gm check</Mono> exits 1 when an <Mono>error</Mono> check fails and
        2 when the checks file is invalid; agents run the same checks with the{" "}
        <Mono>check_changes</Mono> MCP tool. Format:{" "}
        <Mono>docs/reference/checks.md</Mono>.
      </p>
    </div>
  )
}
