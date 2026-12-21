import { WandSparklesIcon } from "lucide-react"
import type { RulesReport } from "@/api/types"
import { Mono } from "@/components/app/page"
import { PreviewBadge, PreviewOnly, SoonButton } from "@/components/app/preview"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { AgentChip, EnforcedBadge } from "./shared"

export function Unified({ rules }: { rules: RulesReport }) {
  const total = rules.agents.filter((a) => a.has_instructions).length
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
            </TableRow>
          </TableHeader>
          <TableBody>
            {rules.unified.length === 0 && (
              <TableRow>
                <TableCell
                  colSpan={3}
                  className="py-8 text-center text-muted-foreground"
                >
                  No rules found.
                </TableCell>
              </TableRow>
            )}
            {rules.unified.map((r, i) => {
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
                </TableRow>
              )
            })}
          </TableBody>
        </Table>
      </div>
      <PreviewOnly>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-xl border border-dashed px-4 py-3 text-xs text-muted-foreground">
          <PreviewBadge label="sample" />
          <span className="text-foreground">Use pnpm, not npm</span>
          <span className="font-mono">applied 31 · useful 24</span>
          <span>
            An invented rule. Planned: count how often each of your rules shaped
            what an agent did, and whether the result was kept.
          </span>
        </div>
      </PreviewOnly>
    </div>
  )
}
