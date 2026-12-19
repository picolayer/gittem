import { useState } from "react"
import { Link } from "react-router"
import {
  BellRingIcon,
  CircleAlertIcon,
  ExternalLinkIcon,
  Loader2Icon,
  TrashIcon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type { WatchEvent, WatchEventKind } from "@/api/types"
import { useApi } from "@/api/use-api"
import {
  EmptyState,
  Mono,
  Page,
  DocsLink,
  PageHeader,
  SectionTitle,
} from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { timeAgo } from "@/lib/format"
import { cn } from "@/lib/utils"
import { errorText } from "@/lib/errors"

const KIND: Record<
  WatchEventKind,
  { label: string; tone: "bad" | "good" | "info" }
> = {
  merged: { label: "merged", tone: "good" },
  closed: { label: "closed", tone: "info" },
  reopened: { label: "reopened", tone: "info" },
  ci_failed: { label: "CI failed", tone: "bad" },
  ci_passed: { label: "CI passed", tone: "good" },
  approved: { label: "approved", tone: "good" },
  changes_requested: { label: "changes requested", tone: "bad" },
  conflict: { label: "conflict", tone: "bad" },
  base_moved: { label: "target moved", tone: "info" },
  job_failed: { label: "job failed", tone: "bad" },
  job_succeeded: { label: "job passed", tone: "good" },
  ready: { label: "ready to merge", tone: "good" },
  not_ready: { label: "needs the author", tone: "bad" },
}

const PICKABLE: WatchEventKind[] = [
  "merged",
  "closed",
  "ci_failed",
  "ci_passed",
  "approved",
  "changes_requested",
  "conflict",
  "base_moved",
  "job_failed",
  "ready",
  "not_ready",
]

const DEFAULT_PICK: WatchEventKind[] = [
  "merged",
  "closed",
  "ci_failed",
  "ci_passed",
  "approved",
  "changes_requested",
  "conflict",
]

function KindBadge({ kind }: { kind: WatchEventKind }) {
  const k = KIND[kind] ?? { label: kind, tone: "info" }
  return (
    <span
      className={cn(
        "inline-flex w-32 shrink-0 items-center justify-center rounded-md border px-1.5 py-0.5 text-[10px]",
        k.tone === "bad" && "border-destructive/40 text-destructive",
        k.tone === "good" &&
          "border-emerald-500/40 text-emerald-600 dark:text-emerald-400",
        k.tone === "info" && "text-muted-foreground"
      )}
    >
      {k.label}
    </span>
  )
}

function EventRow({ e }: { e: WatchEvent }) {
  return (
    <li className="flex items-baseline gap-3 px-4 py-2 text-[13px]">
      <KindBadge kind={e.kind} />
      <span className="min-w-0 flex-1">
        <span className="block truncate">{e.title}</span>
        {e.detail && (
          <span className="block truncate font-mono text-[11px] text-muted-foreground">
            {e.detail}
          </span>
        )}
      </span>
      {e.watches.length > 0 && (
        <Badge variant="secondary" className="shrink-0 text-[10px]">
          woke {e.watches.length}
        </Badge>
      )}
      {e.jobs.map((j) => (
        <Link
          key={j}
          to={`/jobs/${j}`}
          className="shrink-0 font-mono text-[11px] text-muted-foreground hover:text-foreground"
        >
          {j}
        </Link>
      ))}
      {e.url && (
        <a
          href={e.url}
          target="_blank"
          rel="noreferrer"
          className="shrink-0 text-muted-foreground hover:text-foreground"
        >
          <ExternalLinkIcon className="size-3.5" />
        </a>
      )}
      <span className="w-16 shrink-0 text-right text-xs text-muted-foreground">
        {timeAgo(e.at)}
      </span>
    </li>
  )
}

function NewWatch({ onAdded }: { onAdded: () => void }) {
  const [target, setTarget] = useState("")
  const [wake, setWake] = useState("")
  const [events, setEvents] = useState<WatchEventKind[]>(DEFAULT_PICK)
  const [busy, setBusy] = useState(false)
  const toggle = (k: WatchEventKind) =>
    setEvents((v) => (v.includes(k) ? v.filter((x) => x !== k) : [...v, k]))
  const submit = async () => {
    const t = target.trim().replace(/^#/, "")
    const pr = /^\d+$/.test(t) ? Number(t) : undefined
    setBusy(true)
    try {
      await api.addWatch({
        pr,
        branch: pr || !t ? undefined : t,
        events,
        wake: wake.trim() || undefined,
        label: "GUI",
      })
      setTarget("")
      setWake("")
      onAdded()
    } catch (err) {
      toast.error(errorText(err))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="flex flex-col gap-3 rounded-xl border bg-card p-4">
      <div className="flex flex-wrap gap-2">
        <Input
          value={target}
          onChange={(e) => setTarget(e.target.value)}
          placeholder="PR number or branch (empty: whole project)"
          className="h-8 max-w-xs text-[13px]"
        />
        <Input
          value={wake}
          onChange={(e) => setWake(e.target.value)}
          placeholder="Wake command (optional), runs as a job"
          className="h-8 min-w-64 flex-1 font-mono text-[12px]"
        />
        <Button size="sm" onClick={submit} disabled={busy || !events.length}>
          {busy && <Loader2Icon className="size-3.5 animate-spin" />}
          Watch
        </Button>
      </div>
      <div className="flex flex-wrap gap-1.5">
        {PICKABLE.map((k) => (
          <button
            key={k}
            type="button"
            onClick={() => toggle(k)}
            className={cn(
              "rounded-md border px-2 py-0.5 text-[11px]",
              events.includes(k)
                ? "border-foreground bg-foreground text-background"
                : "text-muted-foreground hover:text-foreground"
            )}
          >
            {KIND[k].label}
          </button>
        ))}
      </div>
    </div>
  )
}

export function WatchesPage() {
  const projectId = useHub(currentProjectId)
  const version = useHub((s) => s.watchVersion)
  const res = useApi(() => api.watches(projectId), [projectId, version])
  const v = res.data

  const remove = async (id: string) => {
    try {
      await api.removeWatch(id)
      res.reload()
    } catch (err) {
      toast.error(errorText(err))
    }
  }

  return (
    <Page>
      <PageHeader
        title="Watches"
        actions={
          <DocsLink path="guide/in-flight.md#watches">
            How agents wait and get woken
          </DocsLink>
        }
      />

      <SectionTitle>New watch</SectionTitle>
      <NewWatch onAdded={res.reload} />

      {res.error && !v && (
        <EmptyState icon={CircleAlertIcon} title="Couldn't load watches">
          {res.error}
        </EmptyState>
      )}

      {v && (
        <>
          <SectionTitle>Watching ({v.watches.length})</SectionTitle>
          {v.watches.length ? (
            <ul className="flex flex-col divide-y rounded-xl border bg-card">
              {v.watches.map((w) => (
                <li
                  key={w.id}
                  className="flex items-center gap-3 px-4 py-2 text-[13px]"
                >
                  <Mono className="w-40 shrink-0 truncate">
                    {w.pr
                      ? `#${w.pr}`
                      : (w.branch ?? w.worktree ?? "whole project")}
                  </Mono>
                  <span className="min-w-0 flex-1 truncate text-xs text-muted-foreground">
                    {w.events
                      .map((k) => KIND[k as WatchEventKind]?.label ?? k)
                      .join(", ")}
                    {w.wake && (
                      <>
                        {" · wakes "}
                        <span className="font-mono">{w.wake}</span>
                      </>
                    )}
                  </span>
                  {w.label && (
                    <Badge variant="secondary" className="shrink-0 text-[10px]">
                      {w.label}
                    </Badge>
                  )}
                  <span className="shrink-0 text-xs text-muted-foreground">
                    {w.fired
                      ? `fired ${w.fired}×`
                      : w.once
                        ? "once"
                        : "waiting"}
                  </span>
                  <Button
                    variant="ghost"
                    size="icon"
                    className="size-7 shrink-0"
                    aria-label="Stop watching"
                    onClick={() => remove(w.id)}
                  >
                    <TrashIcon className="size-3.5" />
                  </Button>
                </li>
              ))}
            </ul>
          ) : (
            <p className="text-xs text-muted-foreground">
              Nothing is being watched. Agents add watches with the MCP tools{" "}
              <Mono>watch</Mono> and <Mono>wait_for</Mono>, or{" "}
              <Mono>gm wait</Mono>.
            </p>
          )}

          <SectionTitle>Events</SectionTitle>
          {v.events.length ? (
            <ul className="flex flex-col divide-y rounded-xl border bg-card">
              {v.events.map((e) => (
                <EventRow key={e.seq} e={e} />
              ))}
            </ul>
          ) : (
            <EmptyState icon={BellRingIcon} title="No events yet">
              Merges, CI results, reviews, new conflicts and finished jobs show
              up here as they happen.
            </EmptyState>
          )}
        </>
      )}
    </Page>
  )
}
