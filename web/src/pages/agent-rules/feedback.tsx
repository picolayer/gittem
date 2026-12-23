import { useState } from "react"
import { CheckIcon, MegaphoneIcon, Undo2Icon } from "lucide-react"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type {
  FeedbackCount,
  FeedbackIssue,
  FeedbackKind,
  FeedbackReport,
  FeedbackSaid,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import { DocsLink, EmptyState, Mono, SectionTitle } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { showError } from "@/lib/errors"
import { num, timeAgo } from "@/lib/format"

const KIND: Record<
  FeedbackKind,
  { label: string; variant: "destructive" | "secondary" | "outline" }
> = {
  bug: { label: "bug", variant: "destructive" },
  wrong: { label: "wrong", variant: "destructive" },
  request: { label: "request", variant: "secondary" },
  irrelevant: { label: "irrelevant", variant: "outline" },
  helpful: { label: "helpful", variant: "outline" },
}

function Origin({ said }: { said: FeedbackSaid }) {
  const projects = useHub((s) => s.projects)
  const from = [
    said.agent ?? "a person",
    said.project && (projects[said.project]?.name ?? said.project),
    said.branch,
    `gm ${said.version}`,
    timeAgo(said.at),
  ]
  return (
    <span className="text-xs break-words text-muted-foreground">
      {from.filter(Boolean).join(" · ")}
    </span>
  )
}

function Row({
  report: r,
  onDone,
  onIssue,
}: {
  report: FeedbackReport
  onDone: () => void
  onIssue: () => void
}) {
  const said = [...r.said].reverse()
  const [last, ...earlier] = said
  if (!last) return null
  return (
    <li
      data-report={r.id}
      className="flex min-w-0 flex-wrap items-start gap-x-3 gap-y-2 px-4 py-3"
    >
      <Badge
        variant={KIND[r.kind].variant}
        className="mt-0.5 w-20 shrink-0 justify-center"
      >
        {KIND[r.kind].label}
      </Badge>
      <div className="flex min-w-0 flex-1 basis-64 flex-col gap-1">
        <p className="text-sm break-words">{last.text}</p>
        {last.about && (
          <p className="text-xs break-all text-muted-foreground">
            About <Mono>{last.about.what}</Mono>
          </p>
        )}
        <Origin said={last} />
        {(earlier.length > 0 || last.before.length > 0) && (
          <details className="text-xs text-muted-foreground">
            <summary className="w-fit cursor-pointer hover:text-foreground">
              {r.count > 1 ? `Reported ${num(r.count)} times` : "Just before"}
            </summary>
            <div className="mt-1.5 flex flex-col gap-2 border-l pl-3">
              {last.before.length > 0 && (
                <ul className="flex flex-col gap-0.5">
                  {last.before.map((b) => (
                    <li key={`${b.at}-${b.what}`} className="break-all">
                      <Mono>{b.what}</Mono>
                      {b.why && ` — ${b.why}`}
                    </li>
                  ))}
                </ul>
              )}
              {earlier.map((s) => (
                <div key={`${s.at}-${s.session}`} className="flex flex-col">
                  <span className="break-words text-foreground">{s.text}</span>
                  <Origin said={s} />
                </div>
              ))}
            </div>
          </details>
        )}
        {r.done_by && (
          <span className="text-xs text-muted-foreground">
            Marked done by {r.done_by}
          </span>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-1">
        {r.kind !== "helpful" && (
          <Button size="sm" variant="ghost" onClick={onIssue}>
            Make an issue…
          </Button>
        )}
        <Button size="sm" variant="outline" onClick={onDone}>
          {r.done_at ? <Undo2Icon /> : <CheckIcon />}
          {r.done_at ? "Reopen" : "Done"}
        </Button>
      </div>
    </li>
  )
}

/** The exact text that would leave this machine, before GitHub's page opens with it. */
function IssueDialog({
  issue,
  onClose,
}: {
  issue: FeedbackIssue | null
  onClose: () => void
}) {
  return (
    <Dialog open={issue !== null} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>Issue in {issue?.repo}</DialogTitle>
          <DialogDescription>
            The project's name, paths, links and the branch were taken out.
            Check the rest for names that are yours. Nothing is sent until you
            submit it on GitHub.
          </DialogDescription>
        </DialogHeader>
        <div className="flex max-h-80 flex-col gap-2 overflow-auto rounded-lg border bg-muted/40 p-3">
          <p className="font-medium break-words">{issue?.title}</p>
          <pre className="font-mono text-xs break-words whitespace-pre-wrap">
            {issue?.body}
          </pre>
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            Cancel
          </Button>
          <Button
            render={
              <a
                href={issue?.url}
                target="_blank"
                rel="noreferrer"
                onClick={onClose}
              >
                Open on GitHub
              </a>
            }
            nativeButton={false}
          />
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function Counts({ rows, since }: { rows: FeedbackCount[]; since: number }) {
  const n = (v: number) => (v ? num(v) : "–")
  return (
    <div data-slot="feedback-counts" className="flex flex-col gap-3">
      <SectionTitle>What agents were given in this project</SectionTitle>
      <p className="-mt-1 text-xs text-muted-foreground">
        Since {new Date(since).toLocaleDateString()}, what was complained about
        most first. Nothing is turned off by itself: a setting goes in{" "}
        <Mono>.gittem/project.yaml</Mono>.
      </p>
      <div className="rounded-xl border bg-card">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Context</TableHead>
              <TableHead className="text-right">Given</TableHead>
              <TableHead className="text-right">Tokens</TableHead>
              <TableHead className="text-right">Irrelevant</TableHead>
              <TableHead className="text-right">Wrong</TableHead>
              <TableHead className="text-right">Helpful</TableHead>
              <TableHead>Turn off with</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody className="tabular-nums">
            {rows.map((c) => (
              <TableRow key={`${c.tool}-${c.kind}`}>
                <TableCell>{c.label}</TableCell>
                <TableCell className="text-right">
                  {c.given === null ? "" : num(c.given)}
                </TableCell>
                <TableCell className="text-right">
                  {c.tokens === null ? "" : num(c.tokens)}
                </TableCell>
                <TableCell className="text-right">{n(c.irrelevant)}</TableCell>
                <TableCell className="text-right">{n(c.wrong)}</TableCell>
                <TableCell className="text-right">{n(c.helpful)}</TableCell>
                <TableCell>{c.setting && <Mono>{c.setting}</Mono>}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
    </div>
  )
}

/** What agents and people say about gittem, and which kinds of context earn their tokens. */
export function FeedbackTab({ projectId }: { projectId: string | null }) {
  const version = useHub((s) => s.feedbackVersion)
  const res = useApi(() => api.feedback(), [version])
  const [state, setState] = useState<"open" | "done">("open")
  const [issue, setIssue] = useState<FeedbackIssue | null>(null)
  const all = res.data?.reports ?? []
  const open = all.filter((r) => !r.done_at)
  const shown = state === "open" ? open : all.filter((r) => r.done_at)
  const counts = res.data?.counts
  const rows = (projectId && counts?.projects[projectId]) || []

  const done = (r: FeedbackReport) =>
    api
      .feedbackDone([r.id], !r.done_at)
      .then(res.reload, (e: unknown) => showError("Couldn't change it", e))
  const makeIssue = (r: FeedbackReport) =>
    api
      .feedbackIssue(r.id)
      .then(setIssue, (e: unknown) => showError("Couldn't write the issue", e))

  return (
    <div className="flex flex-col gap-6">
      {res.error && !res.data && (
        <p className="text-sm text-destructive">{res.error}</p>
      )}
      {res.data && (
        <div className="flex flex-col gap-3">
          <SectionTitle
            right={
              <DocsLink path="guide/feedback.md">How agents report</DocsLink>
            }
          >
            Reports from all projects
          </SectionTitle>
          <Tabs
            value={state}
            onValueChange={(v) => setState(v === "done" ? "done" : "open")}
          >
            <TabsList>
              <TabsTrigger value="open">Open · {open.length}</TabsTrigger>
              <TabsTrigger value="done">
                Done · {all.length - open.length}
              </TabsTrigger>
            </TabsList>
          </Tabs>
          {shown.length === 0 ? (
            <EmptyState
              icon={MegaphoneIcon}
              title={state === "open" ? "Nothing to look at" : "Nothing done"}
            >
              Agents say here what in gittem didn't work, was missing or didn't
              help. You can too: <Mono>gm feedback bug "…"</Mono>
            </EmptyState>
          ) : (
            <ul className="flex flex-col divide-y rounded-xl border bg-card">
              {shown.map((r) => (
                <Row
                  key={r.id}
                  report={r}
                  onDone={() => void done(r)}
                  onIssue={() => void makeIssue(r)}
                />
              ))}
            </ul>
          )}
        </div>
      )}
      {counts && rows.length > 0 && <Counts rows={rows} since={counts.since} />}
      <IssueDialog issue={issue} onClose={() => setIssue(null)} />
    </div>
  )
}
