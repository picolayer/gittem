import { CheckIcon, InfoIcon } from "lucide-react"
import type { AgentId, McpReport, RulesReport } from "@/api/types"
import { SectionTitle } from "@/components/app/page"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip"
import { cn } from "@/lib/utils"

export function Coverage({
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
                    title={`${a.reads} (its documentation, checked ${a.checked})`}
                  >
                    <a
                      href={a.source}
                      target="_blank"
                      rel="noreferrer"
                      className="hover:underline"
                    >
                      {a.reads}
                    </a>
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
