import { useMemo, useState } from "react"
import { useSearchParams } from "react-router"
import {
  BookCheckIcon,
  CheckIcon,
  CircleAlertIcon,
  FileTextIcon,
  Loader2Icon,
  PlugIcon,
  RefreshCwIcon,
  SplitIcon,
} from "lucide-react"
import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import { useApi } from "@/api/use-api"
import { EmptyState, Mono, Page, PageHeader, Stat } from "@/components/app/page"
import { Button } from "@/components/ui/button"
import { QualityTab } from "./quality"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { duration, num, timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"
import { ChecksTab } from "./checks"
import { Coverage } from "./coverage"
import { FilesByAgent } from "./files"
import { FRESHNESS, Findings } from "./findings"
import { McpServers } from "./mcp"
import { Unified } from "./unified"
import { NotesTab } from "./notes"
import { LedgerTab } from "./ledger"
import { ToolchainTab } from "./toolchain"
import { DocsTab } from "./docs"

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
          <TabsTrigger value="docs">Docs</TabsTrigger>
          <TabsTrigger value="notes">Notes</TabsTrigger>
          <TabsTrigger value="told">Told</TabsTrigger>
          <TabsTrigger value="tools">Toolchain</TabsTrigger>
        </TabsList>
      </Tabs>

      {tab === "docs" ? (
        <DocsTab projectId={projectId} />
      ) : tab === "notes" ? (
        <NotesTab projectId={projectId} />
      ) : tab === "told" ? (
        <LedgerTab />
      ) : tab === "tools" ? (
        <ToolchainTab projectId={projectId} />
      ) : tab === "checks" ? (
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
