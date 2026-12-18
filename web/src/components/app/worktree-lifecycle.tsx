import { useCallback, useEffect, useState } from "react"
import {
  ArchiveRestoreIcon,
  Loader2Icon,
  PlusIcon,
  RefreshCwIcon,
  Trash2Icon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type { Worktree, WorktreeLifecycle } from "@/api/types"
import { Mono } from "@/components/app/page"
import { Button } from "@/components/ui/button"
import { Checkbox } from "@/components/ui/checkbox"
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { timeAgo } from "@/lib/format"

const secs = (ms: number) => `${(ms / 1000).toFixed(1)}s`

/**
 * The template, the trash and who made each worktree. Reloaded on lifecycle events, and when a
 * worktree appears or goes away (the watcher can list a new one just after the event).
 */
export function useLifecycle() {
  const version = useHub((s) => s.worktreeLifecycleVersion)
  const project = useHub(currentProjectId)
  const paths = useHub((s) => Object.keys(s.worktrees).sort().join("\n"))
  const [data, setData] = useState<WorktreeLifecycle | null>(null)
  const load = useCallback(() => {
    api.worktreeLifecycle().then(setData, () => {})
  }, [])
  useEffect(() => {
    load()
  }, [load, version, project, paths])
  return data
}

export function NewWorktreeButton({
  base,
  onCreated,
}: {
  base?: string
  onCreated?: (path: string) => void
}) {
  const [open, setOpen] = useState(false)
  const [branch, setBranch] = useState("")
  const [from, setFrom] = useState("")
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const submit = async () => {
    if (busy || !branch.trim()) return
    setBusy(true)
    setError(null)
    try {
      const c = await api.createWorktree({
        branch: branch.trim(),
        base: from.trim() || undefined,
      })
      setOpen(false)
      setBranch("")
      setFrom("")
      onCreated?.(c.path)
      const failed = c.steps.filter((s) => !s.ok)
      const msg = `${c.branch} ready in ${secs(c.ms)}`
      const description = [
        c.path,
        c.port_offset ? `services on their port + ${c.port_offset}` : null,
        failed.length
          ? `setup failed: ${failed.map((f) => f.name).join(", ")}`
          : null,
      ]
        .filter(Boolean)
        .join(" · ")
      if (failed.length) toast.warning(msg, { description })
      else toast.success(msg, { description })
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <Button size="sm" onClick={() => setOpen(true)}>
        <PlusIcon />
        New worktree
      </Button>
      <Dialog open={open} onOpenChange={(o) => !busy && setOpen(o)}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>New worktree</DialogTitle>
          </DialogHeader>
          <form
            className="flex flex-col gap-3"
            onSubmit={(e) => {
              e.preventDefault()
              submit()
            }}
          >
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="wt-branch">Branch</Label>
              <Input
                id="wt-branch"
                autoFocus
                value={branch}
                onChange={(e) => setBranch(e.target.value)}
                placeholder="feat/login"
              />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="wt-base">From</Label>
              <Input
                id="wt-base"
                value={from}
                onChange={(e) => setFrom(e.target.value)}
                placeholder={base ?? "default branch"}
              />
            </div>
            {error && <p className="text-sm text-destructive">{error}</p>}
            <DialogFooter>
              <Button type="submit" disabled={busy || !branch.trim()}>
                {busy && <Loader2Icon className="animate-spin" />}
                Create
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </>
  )
}

export function RemoveWorktreeButton({ w }: { w: Worktree }) {
  const [open, setOpen] = useState(false)
  const [deleteBranch, setDeleteBranch] = useState(true)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const submit = async () => {
    setBusy(true)
    setError(null)
    try {
      const r = await api.removeWorktree({
        path: w.path,
        force: w.changed > 0,
        delete_branch: deleteBranch,
      })
      setOpen(false)
      toast.success(`Removed ${w.branch ?? w.path}`, {
        description: [
          r.trash ? "in the trash: restore it below" : null,
          r.branch_deleted ? "branch deleted" : null,
          ...r.notes,
        ]
          .filter(Boolean)
          .join(" · "),
      })
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <Button
        size="sm"
        variant="outline"
        onClick={(e) => {
          e.stopPropagation()
          setOpen(true)
        }}
      >
        <Trash2Icon />
        Remove
      </Button>
      <Dialog open={open} onOpenChange={(o) => !busy && setOpen(o)}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Remove {w.branch ?? "worktree"}</DialogTitle>
          </DialogHeader>
          <div className="flex min-w-0 flex-col gap-3 text-sm">
            <Mono className="text-xs break-all text-muted-foreground">
              {w.path}
            </Mono>
            {w.changed > 0 && (
              <p>
                {w.changed} uncommitted change{w.changed === 1 ? "" : "s"} go to
                the trash with it.
              </p>
            )}
            {w.branch && (
              <label className="flex items-center gap-2">
                <Checkbox
                  checked={deleteBranch}
                  onCheckedChange={(c) => setDeleteBranch(c === true)}
                />
                Delete the branch if all its commits are pushed or merged
              </label>
            )}
            {error && <p className="text-destructive">{error}</p>}
          </div>
          <DialogFooter>
            <Button variant="destructive" disabled={busy} onClick={submit}>
              {busy && <Loader2Icon className="animate-spin" />}
              Remove
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  )
}

export function TemplateLine({
  life,
  now,
}: {
  life: WorktreeLifecycle
  now: number
}) {
  const [busy, setBusy] = useState(false)
  const t = life.template
  if (!t && life.steps.length === 0) return null
  const build = async () => {
    setBusy(true)
    try {
      const r = await api.buildWorktreeTemplate()
      toast.success(`Template at ${r.commit.slice(0, 10)}`, {
        description: `in ${secs(r.ms)}`,
      })
    } catch (e) {
      toast.error("Couldn't build the template", {
        description: e instanceof Error ? e.message : String(e),
      })
    } finally {
      setBusy(false)
    }
  }
  const failed = t?.steps.filter((s) => !s.ok) ?? []
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
      <span className="font-medium text-foreground">Template</span>
      {t ? (
        <>
          <span>
            {t.base} · <Mono>{t.commit.slice(0, 10)}</Mono>
          </span>
          <span>{Object.keys(t.hashes).join(", ") || "no steps"} ready</span>
          {failed.length > 0 && (
            <span
              className="text-destructive"
              title={failed.map((f) => `${f.name}: ${f.tail}`).join("\n\n")}
            >
              {failed.map((f) => f.name).join(", ")} failed
            </span>
          )}
          <span>built {timeAgo(t.built, now)}</span>
        </>
      ) : (
        <span>not built: {life.steps.map((s) => s.name).join(", ")}</span>
      )}
      <Button
        size="xs"
        variant="ghost"
        className="h-6 px-2"
        disabled={busy}
        onClick={build}
      >
        {busy ? <Loader2Icon className="animate-spin" /> : <RefreshCwIcon />}
        {t ? "Update" : "Build"}
      </Button>
    </div>
  )
}

export function Trash({ life, now }: { life: WorktreeLifecycle; now: number }) {
  const [busy, setBusy] = useState<string | null>(null)
  if (life.trash.length === 0) return null
  const restore = async (id: string) => {
    setBusy(id)
    try {
      const r = await api.restoreWorktree(id)
      toast.success("Restored", { description: r.path })
    } catch (e) {
      toast.error("Couldn't restore it", {
        description: e instanceof Error ? e.message : String(e),
      })
    } finally {
      setBusy(null)
    }
  }
  return (
    <div className="flex flex-col gap-2">
      <h2 className="text-sm font-medium">Removed</h2>
      <div className="overflow-hidden rounded-xl border">
        {life.trash.map((e) => (
          <div
            key={e.id}
            className="flex min-w-0 items-center gap-3 border-b px-4 py-2 text-xs last:border-b-0"
          >
            <Mono className="min-w-0 flex-1 truncate text-[13px]">
              {e.branch ?? e.path}
            </Mono>
            {e.changed > 0 && (
              <span className="shrink-0 text-muted-foreground">
                {e.changed} uncommitted
              </span>
            )}
            <span className="w-20 shrink-0 text-right text-muted-foreground tabular-nums">
              {timeAgo(e.removed, now)}
            </span>
            <Button
              size="sm"
              variant="outline"
              disabled={busy !== null}
              onClick={() => restore(e.id)}
            >
              {busy === e.id ? (
                <Loader2Icon className="animate-spin" />
              ) : (
                <ArchiveRestoreIcon />
              )}
              Restore
            </Button>
          </div>
        ))}
      </div>
    </div>
  )
}
