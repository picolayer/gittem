import { useEffect, useRef, useState } from "react"
import { useSearchParams } from "react-router"
import {
  BotIcon,
  Code2Icon,
  FilesIcon,
  InfoIcon,
  NetworkIcon,
  RefreshCwIcon,
  ServerCogIcon,
  SquareFunctionIcon,
  WorkflowIcon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import { Mono, Page, PageHeader } from "@/components/app/page"
import { SoonButton } from "@/components/app/preview"
import { Button } from "@/components/ui/button"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { usePrefs } from "@/lib/prefs"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { duration, num, timeAgo } from "@/lib/format"
import { langColor, langLabel } from "@/lib/lang"
import { useNow } from "@/lib/use-now"
import { FilesTab } from "./files-tab"
import { GraphTab } from "./graph-tab"
import { SymbolsTab } from "./symbols-tab"

export function CodePage() {
  const [params, setParams] = useSearchParams()
  const tab = params.get("tab") ?? "symbols"
  const [visited, setVisited] = useState(() => new Set([tab]))
  if (!visited.has(tab)) setVisited(new Set(visited).add(tab))

  const hideTests = usePrefs((s) => s.hideTests)
  const setHideTests = usePrefs((s) => s.setHideTests)
  const code = useHub((s) => s.code)
  const setCode = useHub((s) => s.setCode)
  // Files and symbols in the URL belong to one project: drop them when the project changes.
  const projectId = useHub(currentProjectId)
  const lastProject = useRef(projectId)
  useEffect(() => {
    if (lastProject.current === projectId) return
    lastProject.current = projectId
    setParams({ tab }, { replace: true })
  }, [projectId, tab, setParams])
  const now = useNow(10000)

  const langs = code
    ? Object.entries(code.languages).sort((a, b) => b[1] - a[1])
    : []

  return (
    <Page className="min-h-0 max-w-none flex-1">
      <PageHeader
        icon={Code2Icon}
        title="Code"
        description={
          code ? (
            <>
              <Mono>{code.repo}</Mono> · {num(code.files)} files ·{" "}
              {num(code.symbols)} symbols · {num(code.edges)} edges · indexed{" "}
              {timeAgo(code.indexed_at, now)} in {duration(code.duration_ms)}
            </>
          ) : (
            "A live code index: symbols, references and a dependency graph, built on the hub with tree-sitter."
          )
        }
        actions={
          <>
            <SoonButton feature="Hosted LSP for agents" stage={2}>
              <ServerCogIcon /> Hosted LSP
            </SoonButton>
            <SoonButton feature="Explain impact with an agent" stage={2}>
              <BotIcon /> Explain impact
            </SoonButton>
            <SoonButton feature="Execution-flow tracing" stage={2}>
              <WorkflowIcon /> Trace flow
            </SoonButton>
            <Button
              variant="outline"
              onClick={() =>
                toast.promise(
                  api.reindex().then((s) => {
                    setCode(s)
                    return s
                  }),
                  {
                    loading: "Reindexing…",
                    success: (s) =>
                      `Indexed ${num(s.symbols)} symbols in ${duration(s.duration_ms)}`,
                    error: "Reindex failed",
                  }
                )
              }
            >
              <RefreshCwIcon /> Reindex
            </Button>
          </>
        }
      />

      <div className="flex flex-wrap items-center justify-between gap-3">
        <Tabs
          value={tab}
          onValueChange={(v) => {
            // Keep the graph's folder when coming back to it.
            const next = new URLSearchParams({ tab: String(v) })
            const dir = params.get("dir")
            if (dir) next.set("dir", dir)
            setParams(next)
          }}
        >
          <TabsList>
            <TabsTrigger value="symbols">
              <SquareFunctionIcon /> Symbols
            </TabsTrigger>
            <TabsTrigger value="files">
              <FilesIcon /> Files
            </TabsTrigger>
            <TabsTrigger value="graph">
              <NetworkIcon /> Graph
            </TabsTrigger>
          </TabsList>
        </Tabs>
        <div className="flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
          <Label className="flex cursor-pointer items-center gap-2 rounded-md border px-2.5 py-1.5 text-xs font-normal text-foreground">
            <Switch
              size="sm"
              checked={hideTests}
              onCheckedChange={(v) => setHideTests(v)}
            />
            Hide test files
          </Label>
          {langs.map(([l, v]) => (
            <span key={l} className="flex items-center gap-1.5">
              <span
                className="size-2 rounded-full"
                style={{ background: langColor(l) }}
              />
              {langLabel(l)} <span className="font-mono">{num(v)}</span>
            </span>
          ))}
          <span className="flex items-center gap-1.5 rounded-md border border-dashed px-2 py-1">
            <InfoIcon className="size-3.5" />
            References are matched by name, not by type
          </span>
        </div>
      </div>

      {/* Tabs stay mounted once visited, so switching back is instant and keeps scroll and state. */}
      {visited.has("symbols") && (
        <div
          hidden={tab !== "symbols"}
          className="flex min-h-0 flex-1 flex-col"
        >
          <SymbolsTab key={projectId ?? ""} active={tab === "symbols"} />
        </div>
      )}
      {visited.has("files") && (
        <div hidden={tab !== "files"} className="flex min-h-0 flex-1 flex-col">
          <FilesTab key={projectId ?? ""} active={tab === "files"} />
        </div>
      )}
      {visited.has("graph") && (
        <div hidden={tab !== "graph"} className="flex min-h-0 flex-1 flex-col">
          <GraphTab key={projectId ?? ""} active={tab === "graph"} />
        </div>
      )}
    </Page>
  )
}
