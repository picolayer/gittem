import { lazy, Suspense, useEffect, useState } from "react"
import { Link, useLocation } from "react-router"
import {
  CheckIcon,
  ChevronsUpDownIcon,
  FolderGit2Icon,
  FolderPlusIcon,
  RefreshCwIcon,
  SettingsIcon,
  Trash2Icon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type { Project } from "@/api/types"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu"
import { SidebarMenuButton, SidebarMenuItem } from "@/components/ui/sidebar"
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip"
import { num, timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"
import { StatusDot } from "./status"
import { showError } from "@/lib/errors"
import { Pressable } from "@/components/ui/pressable"

export function useProjects() {
  const projects = useHub((s) => s.projects)
  return Object.values(projects).sort((a, b) =>
    a.default === b.default ? a.name.localeCompare(b.name) : a.default ? -1 : 1
  )
}

export function useCurrentProject(): Project | null {
  return useHub((s) => {
    const id = currentProjectId(s)
    return id ? (s.projects[id] ?? null) : null
  })
}

function ProjectStatusDot({ p }: { p: Project }) {
  const tone =
    p.status === "ready"
      ? "success"
      : p.status === "error"
        ? "destructive"
        : "warning"
  return (
    <StatusDot label={p.status} tone={tone} pulse={p.status === "indexing"} />
  )
}

export function projectMeta(p: Project): string {
  if (p.status === "error") return p.error ?? "indexing failed"
  if (p.status !== "ready" || !p.summary)
    return p.status === "indexing" ? "indexing…" : "waiting to index"
  return `${num(p.summary.files)} files · ${num(p.summary.symbols)} symbols`
}

/** Project chooser at the bottom of the left menu (opens upward). Hidden on hubs older than projects. */
export function SidebarProjectSwitcher() {
  const projects = useProjects()
  const current = useCurrentProject()
  const setProject = useHub((s) => s.setProject)
  const [adding, setAdding] = useState(false)
  const hubKnowsProjects = useHub((s) => s.hub?.projects !== undefined)
  // Keep its height while the hub loads, so the footer doesn't jump.
  if (!hubKnowsProjects) return <div className="h-12" aria-hidden />

  return (
    <SidebarMenuItem>
      <DropdownMenu>
        <DropdownMenuTrigger
          data-project-switcher
          render={
            <SidebarMenuButton
              size="lg"
              tooltip={current?.name ?? "Projects"}
              className="data-popup-open:bg-sidebar-accent"
            />
          }
        >
          <span className="flex size-8 shrink-0 items-center justify-center rounded-md border bg-background">
            <FolderGit2Icon className="size-4" />
          </span>
          <span className="flex min-w-0 flex-1 flex-col text-left leading-tight">
            <span className="truncate text-[13px] font-medium">
              <span className="sr-only">Switch project: </span>
              {current?.name ?? "No project"}
            </span>
            <span className="truncate text-[11px] text-sidebar-foreground/75">
              {current ? projectMeta(current) : "Add one to start"}
            </span>
          </span>
          <ChevronsUpDownIcon className="ml-auto size-3.5 shrink-0 opacity-60" />
        </DropdownMenuTrigger>
        <DropdownMenuContent className="w-72" side="top" align="start">
          <DropdownMenuGroup>
            <DropdownMenuLabel>Projects on this hub</DropdownMenuLabel>
            {projects.length === 0 && (
              <div className="px-1.5 py-2 text-xs text-muted-foreground">
                No projects yet.
              </div>
            )}
            {projects.map((p) => (
              <DropdownMenuItem
                key={p.id}
                onClick={() => setProject(p.id)}
                className="items-start gap-2 py-1.5"
              >
                <span className="mt-1.5">
                  <ProjectStatusDot p={p} />
                </span>
                <span className="min-w-0 flex-1">
                  <span className="flex items-center gap-1.5">
                    <span className="truncate font-medium">{p.name}</span>
                    {p.default && (
                      <span className="text-[10px] text-muted-foreground uppercase">
                        default
                      </span>
                    )}
                  </span>
                  <span className="block truncate text-xs text-muted-foreground">
                    {projectMeta(p)}
                  </span>
                </span>
                {current?.id === p.id && (
                  <CheckIcon className="mt-1 size-3.5" />
                )}
              </DropdownMenuItem>
            ))}
          </DropdownMenuGroup>
          <DropdownMenuSeparator />
          <DropdownMenuItem onClick={() => setAdding(true)}>
            <FolderPlusIcon /> Add project…
          </DropdownMenuItem>
          <DropdownMenuItem render={<Link to="/#projects" />}>
            <SettingsIcon /> Manage projects
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      <AddProjectDialog open={adding} onOpenChange={setAdding} />
    </SidebarMenuItem>
  )
}

// The dialog loads on first use, so it stays out of the bundle every page needs.
const LazyAddProjectDialog = lazy(() =>
  import("./add-project-dialog").then((m) => ({ default: m.AddProjectDialog }))
)

export function AddProjectDialog(props: {
  open: boolean
  onOpenChange: (o: boolean) => void
}) {
  const [wanted, setWanted] = useState(props.open)
  if (props.open && !wanted) setWanted(true)
  if (!wanted) return null
  return (
    <Suspense fallback={null}>
      <LazyAddProjectDialog {...props} />
    </Suspense>
  )
}

/** Projects with switch, reindex and remove. Used on the Overview. */
export function ProjectsList() {
  const projects = useProjects()
  const current = useCurrentProject()
  const setProject = useHub((s) => s.setProject)
  const upsertProject = useHub((s) => s.upsertProject)
  const [adding, setAdding] = useState(false)
  const [confirming, setConfirming] = useState<string | null>(null)
  const now = useNow(10000)
  const { hash } = useLocation()
  useEffect(() => {
    if (hash === "#projects")
      document
        .getElementById("projects")
        ?.scrollIntoView({ block: "start", behavior: "smooth" })
  }, [hash])

  const reindex = (p: Project) =>
    toast.promise(
      api.reindexProject(p.id).then((v) => {
        upsertProject(v)
        return v
      }),
      {
        loading: `Reindexing ${p.name}…`,
        success: (v) => `${v.name}: ${projectMeta(v)}`,
        error: (e: Error) => e.message,
      }
    )

  const remove = async (p: Project) => {
    try {
      await api.removeProject(p.id)
      toast(`Removed ${p.name} from gittem`, {
        description: "Its files were not touched.",
      })
    } catch (e) {
      showError("Couldn't remove the project", e)
    } finally {
      setConfirming(null)
    }
  }

  return (
    <div
      id="projects"
      className="flex flex-col divide-y rounded-xl border bg-card"
    >
      {projects.length === 0 && (
        <div className="p-6 text-center text-sm text-muted-foreground">
          No projects yet. Add a repository folder to index it.
        </div>
      )}
      {projects.map((p) => {
        const active = current?.id === p.id
        return (
          <div
            key={p.id}
            className={cn(
              "group flex items-center gap-3 px-4 py-3",
              active && "bg-muted/40"
            )}
          >
            <Pressable
              onClick={() => setProject(p.id)}
              className="flex min-w-0 flex-1 items-center gap-3 text-left outline-hidden"
              aria-label={`Switch to ${p.name}`}
            >
              <div className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted text-foreground/80">
                <FolderGit2Icon className="size-4" />
              </div>
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2 text-sm font-medium">
                  <span className="truncate">{p.name}</span>
                  <ProjectStatusDot p={p} />
                  {p.default && (
                    <Badge
                      variant="outline"
                      className="text-[10px] text-muted-foreground"
                    >
                      default
                    </Badge>
                  )}
                  {active && <Badge className="text-[10px]">current</Badge>}
                </div>
                <div
                  className="truncate font-mono text-xs text-muted-foreground"
                  title={p.path}
                >
                  {p.path}
                </div>
              </div>
              <div
                className={cn(
                  "hidden shrink-0 text-right text-xs sm:block",
                  p.status === "error"
                    ? "text-destructive"
                    : "text-muted-foreground"
                )}
              >
                <div className="max-w-64 truncate">{projectMeta(p)}</div>
                {p.summary && (
                  <div className="text-muted-foreground/70">
                    indexed {timeAgo(p.summary.indexed_at, now)}
                  </div>
                )}
              </div>
            </Pressable>
            <Tooltip>
              <TooltipTrigger
                render={
                  <Button
                    variant="ghost"
                    size="icon-sm"
                    aria-label={`Reindex ${p.name}`}
                    onClick={() => reindex(p)}
                    disabled={p.status === "indexing"}
                  >
                    <RefreshCwIcon
                      className={cn(p.status === "indexing" && "animate-spin")}
                    />
                  </Button>
                }
              />
              <TooltipContent>Reindex</TooltipContent>
            </Tooltip>
            {confirming === p.id ? (
              <div className="flex items-center gap-1">
                <Button
                  variant="destructive"
                  size="sm"
                  onClick={() => void remove(p)}
                >
                  Remove
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => setConfirming(null)}
                >
                  Keep
                </Button>
              </div>
            ) : (
              <Tooltip>
                <TooltipTrigger
                  render={
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      aria-label={`Remove ${p.name}`}
                      onClick={() => setConfirming(p.id)}
                    >
                      <Trash2Icon />
                    </Button>
                  }
                />
                <TooltipContent>Remove from gittem (files stay)</TooltipContent>
              </Tooltip>
            )}
          </div>
        )
      })}
      <div className="flex items-center justify-between gap-3 px-4 py-2.5">
        <span className="text-xs text-muted-foreground">
          Removing a project only forgets it; nothing on disk changes.
        </span>
        <Button variant="outline" size="sm" onClick={() => setAdding(true)}>
          <FolderPlusIcon /> Add project
        </Button>
      </div>
      <AddProjectDialog open={adding} onOpenChange={setAdding} />
    </div>
  )
}
