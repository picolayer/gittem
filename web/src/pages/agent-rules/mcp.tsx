import {
  PlugIcon,
  ServerIcon,
  ShieldCheckIcon,
  SparklesIcon,
} from "lucide-react"
import type { McpReport } from "@/api/types"
import { EmptyState, Mono } from "@/components/app/page"
import { PreviewBadge, PreviewOnly, SoonButton } from "@/components/app/preview"
import { Badge } from "@/components/ui/badge"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { cn } from "@/lib/utils"
import { agentName } from "./shared"

export function McpServers({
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
