import { useState } from "react"
import { Link } from "react-router"
import { Loader2Icon, StickyNoteIcon } from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import type { NoteCheck, NotePlaces, NoteRow, NotesView } from "@/api/types"
import { useApi } from "@/api/use-api"
import { EmptyState, Mono, SectionTitle } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { errorText } from "@/lib/errors"
import { num } from "@/lib/format"

import { cn } from "@/lib/utils"
import { fileHref } from "@/pages/code/shared"
import { Textarea } from "@/components/ui/textarea"
import { Pressable } from "@/components/ui/pressable"

const plural = (n: number, w: string) => `${num(n)} ${w}${n === 1 ? "" : "s"}`

const STATE: Record<NoteRow["state"]["state"], [string, string]> = {
  current: ["current", "text-muted-foreground"],
  moved: ["moved", "text-muted-foreground"],
  changed: ["needs a look", "text-warning"],
  orphaned: ["orphaned", "text-destructive"],
}

// crates/gm/src/notes.rs KINDS
const KINDS = ["gotcha", "decision", "rule", "concept", "question", "lesson"]

/** The places a note is on, each a link to its line. */
function PlacesList({ places }: { places: NotePlaces }) {
  const more = places.total - places.at.length
  return (
    <div data-slot="note-places" className="flex flex-col gap-1 text-xs">
      <span className="text-muted-foreground">
        {plural(places.total, "place")} in {plural(places.files, "file")}
      </span>
      <div className="flex flex-wrap gap-x-3 gap-y-0.5 font-mono text-[11px]">
        {places.at.map((p) => (
          <Link
            key={`${p.path}:${p.line}`}
            to={fileHref(p.path, p.line || 1)}
            className="hover:underline"
          >
            {p.path}
            {p.line > 0 && `:${p.line}`}
          </Link>
        ))}
        {more > 0 && (
          <span className="text-muted-foreground">and {num(more)} more</span>
        )}
      </div>
    </div>
  )
}

/** Drafts the check that enforces a note on a pattern, and adds it turned off. */
function MakeCheck({ id }: { id: string }) {
  const [check, setCheck] = useState<NoteCheck | null>(null)
  const [busy, setBusy] = useState(false)
  const draft = async (write: boolean) => {
    setBusy(true)
    try {
      setCheck(await api.noteCheck(id, write))
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusy(false)
    }
  }
  if (!check)
    return (
      <Button
        size="sm"
        variant="outline"
        className="self-start"
        onClick={() => draft(false)}
        disabled={busy}
      >
        Make it a check
      </Button>
    )
  return (
    <div data-slot="note-check" className="flex flex-col gap-2 text-xs">
      <pre className="overflow-x-auto rounded-lg border bg-muted/20 px-3 py-2 font-mono text-[11.5px]">
        {check.yaml}
      </pre>
      <span className="text-muted-foreground">
        {check.violations === 0
          ? "Nothing breaks it today."
          : `${plural(check.violations, "violation")} today. ${check.advice}`}
      </span>
      {check.written ? (
        <span>
          Added to <Mono>.gittem/checks.yaml</Mono>, turned off. Set{" "}
          <Mono>enabled: true</Mono> in a reviewed commit to enforce it.
        </span>
      ) : (
        <Button
          size="sm"
          className="self-start"
          onClick={() => draft(true)}
          disabled={busy}
        >
          Add it, turned off
        </Button>
      )}
    </div>
  )
}

function AddNote({ onAdded }: { onAdded: () => void }) {
  const [anchor, setAnchor] = useState("")
  const [kind, setKind] = useState("gotcha")
  const [text, setText] = useState("")
  const [busy, setBusy] = useState(false)
  const [preview, setPreview] = useState<{
    anchor: string
    places: NotePlaces | null
  } | null>(null)
  const look = async () => {
    setBusy(true)
    try {
      setPreview(await api.previewNote(anchor.trim()))
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusy(false)
    }
  }
  const add = async () => {
    setBusy(true)
    try {
      const r = await api.addNote({ anchor: anchor.trim(), kind, text })
      toast.success(`Wrote ${r.file}`)
      setAnchor("")
      setText("")
      setPreview(null)
      onAdded()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="flex flex-col gap-2 rounded-xl border bg-card p-4">
      <div className="flex flex-wrap gap-2">
        <Input
          value={anchor}
          onChange={(e) => {
            setAnchor(e.target.value)
            setPreview(null)
          }}
          placeholder="Anchor: a file, folder, symbol (session.ts#refresh), pattern (code: fetch($URL) in src/**) or table:orders"
          className="h-8 min-w-80 flex-1 font-mono text-[12px]"
        />
        <div className="flex gap-1">
          {KINDS.map((k) => (
            <Pressable
              key={k}
              aria-pressed={kind === k}
              onClick={() => setKind(k)}
              className={cn(
                "rounded-md border px-2 text-[11px]",
                kind === k
                  ? "border-foreground bg-foreground text-background"
                  : "text-muted-foreground hover:text-foreground"
              )}
            >
              {k}
            </Pressable>
          ))}
        </div>
      </div>
      <Textarea
        value={text}
        onChange={(e) => setText(e.target.value)}
        placeholder="What an agent editing this code should know"
        rows={3}
        className="text-[13px]"
      />
      {preview &&
        (preview.places ? (
          <PlacesList places={preview.places} />
        ) : (
          <span className="text-xs text-muted-foreground">
            On <Mono>{preview.anchor}</Mono>
          </span>
        ))}
      <div className="flex justify-end gap-2">
        <Button
          size="sm"
          variant="outline"
          onClick={look}
          disabled={busy || !anchor.trim()}
        >
          Show where
        </Button>
        <Button
          size="sm"
          onClick={add}
          disabled={busy || !anchor.trim() || !text.trim()}
        >
          {busy && <Loader2Icon className="size-3.5 animate-spin" />}
          Add note
        </Button>
      </div>
    </div>
  )
}

/** Lessons with the same cause: a note wasn't enough, so make it a rule. */
function Repeated({
  items,
  rows,
}: {
  items: NotesView["repeated"]
  rows: NoteRow[]
}) {
  const title = (id: string) =>
    rows.find((r) => r.note.id === id)?.note.text.split("\n")[0] ?? id
  return (
    <div data-slot="repeated-lessons" className="flex flex-col gap-2">
      <SectionTitle>The same cause again · {num(items.length)}</SectionTitle>
      <ul className="flex flex-col divide-y rounded-xl border bg-card">
        {items.map((r) => (
          <li
            key={r.lessons.join()}
            className="flex flex-col gap-1.5 px-4 py-3 text-[13px]"
          >
            <span>
              {plural(r.lessons.length, "lesson")} with one cause:{" "}
              {r.lessons.map(title).join("; ")}
            </span>
            <span className="text-xs text-muted-foreground">
              Make it a rule in <Mono>AGENTS.md</Mono>: {r.rule}
            </span>
            {r.check && (
              <>
                <span className="text-xs text-muted-foreground">
                  A machine can check it. Under <Mono>checks:</Mono> in{" "}
                  <Mono>.gittem/checks.yaml</Mono>:
                </span>
                <pre className="overflow-x-auto rounded-lg border bg-muted/20 px-3 py-2 font-mono text-[11.5px]">
                  {r.check}
                </pre>
              </>
            )}
          </li>
        ))}
      </ul>
    </div>
  )
}

/** Notes pinned to code: what agents are told when they read or edit it, and whether it holds. */
export function NotesTab({ projectId }: { projectId: string | null }) {
  const res = useApi(() => api.notes(), [projectId])
  const rows = res.data?.notes ?? []
  const look = rows.filter(
    (r) => r.state.state === "changed" || r.state.state === "orphaned"
  ).length
  const proposed = rows.filter((r) => r.note.status === "proposed").length
  return (
    <div className="flex flex-col gap-4">
      <AddNote onAdded={res.reload} />
      {res.error && !res.data && (
        <p className="text-sm text-destructive">{res.error}</p>
      )}
      {res.data && !rows.length && (
        <EmptyState icon={StickyNoteIcon} title="No notes yet">
          A note pins what someone learned to a file, folder, symbol, pattern or
          table. Agents are told it when they read or edit that code, and gittem
          says when the code it describes changes.
        </EmptyState>
      )}
      {!!res.data?.repeated?.length && (
        <Repeated items={res.data.repeated} rows={rows} />
      )}
      {rows.length > 0 && (
        <>
          <SectionTitle>
            {plural(rows.length, "note")} ·{" "}
            {look === 1 ? "1 needs a look" : `${num(look)} need a look`} ·{" "}
            {num(proposed)} proposed by agents
          </SectionTitle>
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {rows.map((r) => {
              const [label, cls] = STATE[r.state.state] ?? [r.state.state, ""]
              const where = r.state.path
              return (
                <li key={r.note.id} className="flex flex-col gap-1 px-4 py-3">
                  <div className="flex min-w-0 items-center gap-2 text-[13px]">
                    <Badge variant="outline" className="shrink-0 text-[10px]">
                      {r.note.kind}
                    </Badge>
                    {where ? (
                      <Link
                        to={fileHref(where, r.state.line ?? 1)}
                        className="min-w-0 truncate font-mono text-[12px] hover:underline"
                      >
                        {r.note.anchor}
                      </Link>
                    ) : (
                      <Mono className="min-w-0 truncate text-[12px]">
                        {r.note.anchor}
                      </Mono>
                    )}
                    {r.note.status === "proposed" && (
                      <Badge
                        variant="secondary"
                        className="shrink-0 text-[10px]"
                      >
                        proposed
                      </Badge>
                    )}
                    <span className="flex-1" />
                    <span
                      className={cn("shrink-0 text-xs", cls)}
                      title={r.state.why}
                    >
                      {label}
                    </span>
                  </div>
                  <p className="line-clamp-3 text-xs whitespace-pre-line text-muted-foreground">
                    {r.note.text}
                  </p>
                  {r.state.places && r.state.places.total > 0 && (
                    <PlacesList places={r.state.places} />
                  )}
                  {/^(code|text|regex):/.test(r.note.anchor) && (
                    <MakeCheck id={r.note.id} />
                  )}
                  {!!r.note.also?.length && (
                    <span className="truncate font-mono text-[11px] text-muted-foreground">
                      also on {r.note.also.join(", ")}
                    </span>
                  )}
                  {(r.note.author || r.note.created) && (
                    <span className="text-[11px] text-muted-foreground">
                      {[r.note.author, r.note.created]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                  )}
                </li>
              )
            })}
          </ul>
        </>
      )}
      {res.data?.errors.map((e) => (
        <p key={e} className="text-xs text-destructive">
          {e}
        </p>
      ))}
    </div>
  )
}
