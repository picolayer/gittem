import { WandSparklesIcon } from "lucide-react"
import type { RulesReport } from "@/api/types"
import { Mono } from "@/components/app/page"
import { PreviewBadge, PreviewOnly, SoonButton } from "@/components/app/preview"
import { useShowPreviews } from "@/lib/prefs"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { AgentChip, EnforcedBadge } from "./shared"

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

export function Unified({ rules }: { rules: RulesReport }) {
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
