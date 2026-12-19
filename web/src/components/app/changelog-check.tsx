import { CheckIcon, TriangleAlertIcon } from "lucide-react"

import type { ChangelogEntry, ChangelogView } from "@/api/types"
import { Mono } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Ticks } from "@/components/app/ticks"

/** One entry; `grouped` leaves its type out, for a list under the type's heading. */
export function EntryLine({
  e,
  grouped,
}: {
  e: ChangelogEntry
  grouped?: boolean
}) {
  const label = [grouped ? null : e.type, e.scope].filter(Boolean).join(" · ")
  return (
    <div className="flex min-w-0 items-baseline gap-2 text-[13px]">
      {(label || e.breaking) && (
        <Badge
          variant={e.breaking ? "destructive" : "outline"}
          className="shrink-0 text-[10px]"
        >
          {label}
          {e.breaking ? " · breaking" : ""}
        </Badge>
      )}
      <span className="min-w-0">
        <Ticks text={e.text} />
      </span>
    </div>
  )
}

/** Whether a checkout's change has the changelog entry it needs, and the draft when it hasn't. */
export function ChangelogCheck({ view }: { view: ChangelogView }) {
  const c = view.check
  if (!c) {
    return (
      <p className="text-xs text-muted-foreground">
        {view.check_error ?? "Couldn't compare this checkout with its base."}
      </p>
    )
  }
  if (c.ok) {
    return (
      <div className="flex flex-col gap-1.5">
        <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <CheckIcon className="size-3.5 text-success" />
          {c.entries.length
            ? `This change has ${c.entries.length === 1 ? "its entry" : `${c.entries.length} entries`}.`
            : c.changes
              ? `None needed: ${c.changes} change${c.changes === 1 ? "" : "s"} against the base, none to its public surface (API, routes, migrations).`
              : "None needed: its public surface (API, routes, migrations) didn't change against the base."}
        </p>
        {c.entries.map((e) => (
          <EntryLine key={e.id} e={e} />
        ))}
      </div>
    )
  }
  return (
    <div className="flex flex-col gap-1.5">
      {c.problems.map((p) => (
        <p key={p} className="flex items-start gap-1.5 text-xs text-warning">
          <TriangleAlertIcon className="mt-px size-3.5 shrink-0" />
          <Ticks text={p} />
        </p>
      ))}
      {c.draft && (
        <div className="flex flex-col gap-1 rounded-md border border-dashed px-3 py-2">
          <span className="text-[11px] text-muted-foreground">
            A draft from the change (the agent or you write the final text, with{" "}
            <Mono>gm changelog add</Mono>):
          </span>
          <EntryLine e={c.draft} />
        </div>
      )}
    </div>
  )
}
