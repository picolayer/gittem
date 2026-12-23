import { useEffect, useMemo } from "react"
import { Link, useNavigate } from "react-router"
import { create } from "zustand"
import { BellIcon, BellRingIcon, GitMergeIcon } from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import { useApi } from "@/api/use-api"
import type { ConflictSummary, Watch } from "@/api/types"
import { cn } from "@/lib/utils"
import { Pressable } from "@/components/ui/pressable"

/**
 * Shared pieces that tie in-flight work together: wherever a worktree or pull request is
 * shown, it links to its other views, says whether it will conflict, and can be watched.
 */

/** Where a piece of work is listed in the app. */
export function workHref(w: {
  kind: string
  pr?: number | null
  branch?: string | null
  id: string
}) {
  if (w.kind === "pull_request" && w.pr) return `/pulls?q=${w.pr}`
  return `/worktrees?q=${encodeURIComponent(w.branch ?? w.id)}`
}

type Risk = ConflictSummary["work"][number]

/** Conflict risk per worktree path and per PR number, for the current project. */
export function useConflictRisk() {
  const projectId = useHub(currentProjectId)
  const version = useHub((s) => s.conflictsVersion)
  const res = useApi(() => api.conflictSummary(projectId), [projectId, version])
  return useMemo(() => {
    const byWorktree = new Map<string, Risk>()
    const byPr = new Map<number, Risk>()
    for (const w of res.data?.work ?? []) {
      if (w.kind === "pull_request" && w.pr) byPr.set(w.pr, w)
      else byWorktree.set(w.id, w)
    }
    return { byWorktree, byPr }
  }, [res.data])
}

/** "2 conflicts" / "breaks" / "rebase" chip linking to the Conflicts page, focused on this work. */
export function ConflictBadge({ risk }: { risk: Risk | undefined }) {
  const breaks =
    (risk?.breaks ?? 0) + (risk?.twins ?? 0) + (risk?.migrations ?? 0)
  if (!risk || (!risk.high && !risk.rebase && !breaks)) return null
  const parts = [
    risk.high
      ? `${risk.high} likely conflict${risk.high === 1 ? "" : "s"}`
      : "",
    breaks
      ? `${breaks} break${breaks === 1 ? "" : "s"}: removes what other work uses, uses what it removes, or adds a name or a migration it adds too`
      : "",
    risk.rebase
      ? `${risk.rebase} file${risk.rebase === 1 ? "" : "s"} to rebase`
      : "",
  ].filter(Boolean)
  const tab = risk.high ? "likely" : breaks ? "breaks" : "rebase"
  return (
    <Link
      to={`/conflicts?tab=${tab}&work=${encodeURIComponent(risk.id)}`}
      onClick={(e) => e.stopPropagation()}
      title={parts.join(" · ")}
      className="inline-flex shrink-0 items-center gap-1 rounded-md border border-warning/30 bg-warning/10 px-1.5 py-px text-[11px] text-warning hover:bg-warning/20"
    >
      <GitMergeIcon className="size-3" />
      {risk.high
        ? `${risk.high} conflict${risk.high === 1 ? "" : "s"}`
        : breaks
          ? `${breaks} break${breaks === 1 ? "" : "s"}`
          : "rebase"}
    </Link>
  )
}

interface WatchStore {
  project: string | null
  watches: Watch[] | null
  /** What the newest request was for, so a page of bells asks once. */
  asked: string | null
  load: (project: string | null, version: string) => Promise<void>
}

/** One shared copy of the watch list, so every row's bell doesn't fetch it. */
const useWatchStore = create<WatchStore>((set, get) => ({
  project: null,
  watches: null,
  asked: null,
  load: async (project, version) => {
    const asked = `${project}:${version}`
    if (get().asked === asked) return
    set({ asked })
    // The bells are a convenience: on failure they keep the list they had.
    const v = await api.watches(project).catch(() => null)
    if (get().asked !== asked) return
    set(v ? { project, watches: v.watches } : { asked: null })
  },
}))

export function useWatchList() {
  const projectId = useHub(currentProjectId)
  const version = useHub((s) => s.watchVersion)
  const { project, watches, load } = useWatchStore()
  const reconnect = useHub((s) => s.reconnectVersion)
  // Not `useApi`: that ends its request with the component, and every bell shares this one.
  useEffect(
    () => void load(projectId, `${version}:${reconnect}`),
    [projectId, version, reconnect, load]
  )
  return project === projectId ? (watches ?? []) : []
}

/**
 * A bell: click to be told when this PR or worktree merges, closes, fails CI, gets a review
 * or a new likely conflict (Watches lists them, `gm wait` and MCP `wait_for` pick them up).
 * Click again to stop.
 */
export function WatchButton({
  pr,
  branch,
  worktree,
  label,
  className,
}: {
  pr?: number | null
  branch?: string | null
  worktree?: string | null
  label: string
  className?: string
}) {
  const projectId = useHub(currentProjectId)
  const navigate = useNavigate()
  const watches = useWatchList()
  const existing = watches.find((w) =>
    pr ? w.pr === pr : worktree ? w.worktree === worktree : w.branch === branch
  )
  const toggle = async (e: React.MouseEvent) => {
    e.preventDefault()
    e.stopPropagation()
    try {
      if (existing) {
        await api.removeWatch(existing.id)
        toast(`Stopped watching ${label}`)
      } else {
        await api.addWatch({
          project: projectId,
          ...(pr
            ? { pr }
            : worktree
              ? { worktree }
              : { branch: branch ?? undefined }),
          label,
        })
        toast(`Watching ${label}`, {
          description:
            "Merged, closed, CI, reviews and new conflicts show up on Watches.",
          action: {
            label: "Open",
            onClick: () => void navigate("/watches"),
          },
        })
      }
      await useWatchStore.getState().load(projectId, `now:${Date.now()}`)
    } catch (err) {
      toast.error("Couldn't change the watch", { description: String(err) })
    }
  }
  const Icon = existing ? BellRingIcon : BellIcon
  return (
    <Pressable
      onClick={toggle}
      title={existing ? `Watching ${label}: click to stop` : `Watch ${label}`}
      aria-label={existing ? `Stop watching ${label}` : `Watch ${label}`}
      aria-pressed={!!existing}
      className={cn(
        "inline-flex size-7 shrink-0 items-center justify-center rounded-md outline-hidden hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring",
        existing
          ? "text-foreground"
          : "text-muted-foreground/60 hover:text-foreground",
        className
      )}
    >
      <Icon className="size-3.5" />
    </Pressable>
  )
}
