import { useState } from "react"
import { ChevronRightIcon, HistoryIcon, Loader2Icon } from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type { WorktreeSnapshot } from "@/api/types"
import { useApi } from "@/api/use-api"
import { Mono } from "@/components/app/page"
import { Button } from "@/components/ui/button"
import { Pressable } from "@/components/ui/pressable"
import { showError } from "@/lib/errors"
import { num, timeAgo } from "@/lib/format"
import { cn } from "@/lib/utils"

const FIRST = 5

const HOW: Record<WorktreeSnapshot["differs"][number]["how"], string> = {
  changes: "changes",
  returns: "comes back",
  goes: "goes away",
}

const files = (n: number) => `${num(n)} ${n === 1 ? "file" : "files"}`

/** Put the checkout, or some of its files, back as a snapshot has it. The toast undoes it. */
async function goBack(path: string, id: string, only?: string[]) {
  try {
    const r = await api.worktreeBack({ path, id, files: only })
    toast.success(only ? `${only[0]} is back` : `Back to ${id}`, {
      description: [
        `${files(r.written)} written, ${num(r.removed)} removed`,
        ...r.notes,
      ].join("\n"),
      action: { label: "Undo", onClick: () => void goBack(path, r.undo) },
    })
  } catch (e) {
    showError("Couldn't go back", e)
  }
}

/** The checkout's snapshots: uncommitted work kept before commands that throw it away. */
export function WorktreeSnapshots({
  path,
  state,
  now,
}: {
  path: string
  /** Changes when the checkout does: what differs is read again. */
  state: string
  now: number
}) {
  const version = useHub((s) => s.worktreeLifecycleVersion)
  const { data } = useApi(
    () => api.worktreeSnapshots(path),
    [path, state, version]
  )
  const [all, setAll] = useState(false)
  const [busy, setBusy] = useState<string | null>(null)
  if (!data?.length) return null
  const run = async (id: string, only?: string[]) => {
    setBusy(id)
    await goBack(path, id, only)
    setBusy(null)
  }
  const shown = all ? data : data.slice(0, FIRST)
  return (
    <div className="flex flex-col gap-1">
      <p className="font-medium">
        Snapshots{" "}
        <span className="font-normal text-muted-foreground">
          of uncommitted work, kept for a few days
        </span>
      </p>
      <ul className="flex flex-col">
        {shown.map((s) => (
          <SnapshotRow
            key={s.id}
            s={s}
            now={now}
            busy={busy === s.id}
            disabled={busy !== null}
            onBack={(only) => void run(s.id, only)}
          />
        ))}
      </ul>
      {data.length > FIRST && !all && (
        <Button
          size="xs"
          variant="ghost"
          className="self-start"
          onClick={() => setAll(true)}
        >
          Show all {num(data.length)}
        </Button>
      )}
    </div>
  )
}

function SnapshotRow({
  s,
  now,
  busy,
  disabled,
  onBack,
}: {
  s: WorktreeSnapshot
  now: number
  busy: boolean
  disabled: boolean
  onBack: (only?: string[]) => void
}) {
  const [open, setOpen] = useState(false)
  const same = s.differ === 0 && !s.head_moved && s.stashes.length === 0
  return (
    <li className="flex flex-col">
      <div className="flex min-w-0 items-center gap-2 py-0.5">
        <Pressable
          className="flex min-w-0 flex-1 items-center gap-2 text-left"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          <ChevronRightIcon
            className={cn(
              "size-3 shrink-0 text-muted-foreground transition-transform",
              open && "rotate-90"
            )}
          />
          <span className="min-w-0 truncate" title={s.reason}>
            {s.before && s.kind === "command" ? (
              <>
                before <Mono>{s.before}</Mono>
              </>
            ) : (
              s.reason
            )}
          </span>
          <span className="shrink-0 text-muted-foreground">
            {same ? "as it is now" : `${files(s.differ)} differ`}
          </span>
          <span className="ml-auto shrink-0 text-muted-foreground tabular-nums max-sm:hidden">
            {timeAgo(s.at, now)}
          </span>
        </Pressable>
        <Button
          size="xs"
          variant="outline"
          disabled={disabled || same}
          onClick={() => onBack()}
        >
          {busy ? <Loader2Icon className="animate-spin" /> : <HistoryIcon />}
          Go back
        </Button>
      </div>
      {open && (
        <div className="flex flex-col gap-0.5 pb-2 pl-5 text-muted-foreground">
          <span>
            <Mono>{s.id}</Mono>, {timeAgo(s.at, now)}
            {s.agent ? `, ${s.agent}` : ""}
            {s.session ? ` ${s.session.slice(0, 8)}` : ""}, with{" "}
            {files(s.files)} uncommitted
          </span>
          {s.head_moved && s.head && (
            <span>
              Going back takes {s.branch ?? "HEAD"} to{" "}
              <Mono>{s.head.slice(0, 10)}</Mono>
            </span>
          )}
          {s.stashes.map((x) => (
            <span key={x.oid}>has the stash &quot;{x.message}&quot;</span>
          ))}
          {s.differs.map((d) => (
            <span key={d.path} className="flex min-w-0 items-center gap-2">
              <span className="w-20 shrink-0">{HOW[d.how]}</span>
              <Mono className="min-w-0 truncate text-foreground">{d.path}</Mono>
              {d.how !== "goes" && (
                <Button
                  size="xs"
                  variant="ghost"
                  className="h-5"
                  disabled={disabled}
                  onClick={() => onBack([d.path])}
                >
                  Only this file
                </Button>
              )}
            </span>
          ))}
          {s.differ > s.differs.length && (
            <span>and {num(s.differ - s.differs.length)} more</span>
          )}
          {s.left_out.map((l) => (
            <span key={l.path}>
              without <Mono>{l.path}</Mono>: {l.why}
            </span>
          ))}
        </div>
      )}
    </li>
  )
}
