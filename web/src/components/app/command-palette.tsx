import { useEffect, useState } from "react"
import { useNavigate } from "react-router"
import { BracesIcon, MoonIcon, PlayIcon, RefreshCwIcon } from "lucide-react"

import { api } from "@/api/client"
import { projectState, sortNodes, useHub } from "@/api/store"
import type { CodeSymbol } from "@/api/types"
import {
  Command,
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandSeparator,
  CommandShortcut,
} from "@/components/ui/command"
import { useTheme } from "@/components/theme-provider"
import { useShowPreviews } from "@/lib/prefs"
import { ALL_NAV, ALL_ROADMAP } from "@/nav"
import { NodeKindIcon, StatusDot } from "./status"
import { toast } from "sonner"
import { defaultFilter } from "cmdk"

export function CommandPalette({
  open,
  onOpenChange,
}: {
  open: boolean
  onOpenChange: (o: boolean) => void
}) {
  const navigate = useNavigate()
  const nodes = useHub((s) => s.nodes)
  const { theme, setTheme } = useTheme()
  const previews = useShowPreviews()
  const [query, setQuery] = useState("")
  const [symbols, setSymbols] = useState<CodeSymbol[]>([])

  useEffect(() => {
    const q = query.trim()
    if (!open || !q || projectState(useHub.getState()) !== "ok") return
    // A slower answer to an older query must not replace a newer one.
    let current = true
    const t = window.setTimeout(() => {
      api.symbols(q, 8).then(
        (found) => current && setSymbols(found),
        () => current && setSymbols([])
      )
    }, 40)
    return () => {
      current = false
      window.clearTimeout(t)
    }
  }, [query, open])

  const shownSymbols = query.trim() ? symbols : []

  const go = (to: string) => {
    onOpenChange(false)
    setQuery("")
    void navigate(to)
  }

  return (
    <CommandDialog
      open={open}
      onOpenChange={onOpenChange}
      className="sm:max-w-xl"
    >
      <Command filter={rank}>
        <CommandInput
          placeholder="Jump to a page, symbol or node…"
          value={query}
          onValueChange={setQuery}
        />
        <CommandList className="max-h-[420px]">
          <CommandEmpty>No results.</CommandEmpty>
          <CommandGroup heading="Pages">
            {ALL_NAV.map((n) => (
              <CommandItem
                key={n.to}
                value={`page ${n.title}`}
                keywords={n.keywords}
                onSelect={() => go(n.to)}
              >
                <n.icon />
                {n.title}
                {n.description && (
                  <span className="truncate text-xs text-muted-foreground">
                    {n.description}
                  </span>
                )}
              </CommandItem>
            ))}
          </CommandGroup>
          {previews && query.trim() && (
            <CommandGroup heading="Roadmap (previews)">
              {ALL_ROADMAP.map((n) => (
                <CommandItem
                  key={n.to}
                  value={`preview ${n.title}`}
                  keywords={n.keywords}
                  onSelect={() => go(n.to)}
                >
                  <n.icon />
                  {n.title}
                  <CommandShortcut>preview</CommandShortcut>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {shownSymbols.length > 0 && (
            <CommandGroup heading="Symbols">
              {shownSymbols.map((s) => (
                <CommandItem
                  key={s.id}
                  value={`symbol ${s.id} ${s.name}`}
                  onSelect={() =>
                    go(
                      `/code?tab=symbols&q=${encodeURIComponent(s.name)}&symbol=${encodeURIComponent(s.id)}`
                    )
                  }
                >
                  <BracesIcon />
                  <span className="font-mono">
                    {s.container ? `${s.container}::${s.name}` : s.name}
                  </span>
                  <span className="truncate text-xs text-muted-foreground">
                    {s.kind} · {s.path}:{s.line}
                  </span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          <CommandSeparator />
          {Object.keys(nodes).length > 0 && (
            <CommandGroup heading="Nodes">
              {sortNodes(nodes).map((n) => (
                <CommandItem
                  key={n.id}
                  value={`node ${n.name} ${n.hostname}`}
                  onSelect={() => go(`/nodes#${n.id}`)}
                >
                  <NodeKindIcon kind={n.kind} />
                  {n.name}
                  <CommandShortcut className="flex items-center gap-1.5">
                    <StatusDot
                      label={null}
                      tone={n.status === "online" ? "success" : "muted"}
                    />
                    {n.status}
                  </CommandShortcut>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          <CommandGroup heading="Actions">
            <CommandItem value="action run job" onSelect={() => go("/jobs")}>
              <PlayIcon />
              Run a command on a node
            </CommandItem>
            <CommandItem
              value="action reindex code"
              onSelect={() => {
                onOpenChange(false)
                toast.promise(api.reindex(), {
                  loading: "Reindexing…",
                  success: "Code index rebuilt",
                  error: "Reindex failed",
                })
              }}
            >
              <RefreshCwIcon />
              Reindex code
            </CommandItem>
            <CommandItem
              value="action toggle theme dark light"
              onSelect={() => {
                setTheme(theme === "dark" ? "light" : "dark")
                onOpenChange(false)
              }}
            >
              <MoonIcon />
              Toggle theme
            </CommandItem>
          </CommandGroup>
        </CommandList>
      </Command>
    </CommandDialog>
  )
}

/**
 * Pages and actions are ranked by how well they match; code symbols (already matched by the
 * hub's index) always show, but below any page that matches, so "job" + Enter opens Jobs.
 */
function rank(value: string, search: string, keywords?: string[]) {
  if (value.startsWith("symbol ")) return 0.01
  return defaultFilter(value, search, keywords)
}
