import { useState } from "react"
import { Link } from "react-router"
import {
  BotIcon,
  CheckIcon,
  CircleAlertIcon,
  CopyIcon,
  ExternalLinkIcon,
  FootprintsIcon,
  Loader2Icon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type { Effect } from "@/api/types"
import { useApi } from "@/api/use-api"
import {
  DocsLink,
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { errorText } from "@/lib/errors"
import { num, timeAgo } from "@/lib/format"
import { useCopy } from "@/lib/copy"
import { cn } from "@/lib/utils"
import { Ticks } from "@/components/app/ticks"
import { Pressable } from "@/components/ui/pressable"

/** Kinds that keep running or holding something until someone removes them. */
const LEFTOVER = new Set([
  "watch",
  "job",
  "background",
  "container",
  "compose",
  "database",
  "kept_data",
  "worktree",
  "cluster",
  "schedule",
])

const LABEL: Record<string, string> = {
  watch: "watch",
  job: "job",
  background: "background process",
  container: "container",
  image: "image",
  compose: "compose stack",
  database: "database",
  kept_data: "kept data",
  worktree: "worktree",
  cluster: "cluster",
  schedule: "schedule",
  install: "install",
  deploy: "deploy",
  cloud: "cloud",
  github: "GitHub",
  pull_request: "pull request",
  issue: "issue",
  release: "release",
  branch: "branch",
  tag: "tag",
  volume: "volume",
  network: "network",
  secret: "secret",
}

/** What the action button does for an entry: the hub's own watches and jobs are stopped. */
function action(e: Effect): string {
  if (e.id.startsWith("w-")) return "Remove watch"
  if (e.id.startsWith("job-")) return "Cancel job"
  return "Mark done"
}

/** The last two folders of a path: enough to tell checkouts apart. */
function tail(path: string): string {
  const parts = path.replace(/\/+$/, "").split("/")
  return parts.length > 2 ? `…/${parts.slice(-2).join("/")}` : path
}

function CopyCommand({ text }: { text: string }) {
  const { copied, copy } = useCopy()
  return (
    <Pressable
      title="Copy the command that undoes it"
      onClick={() => void copy(text)}
      className="group flex max-w-full min-w-0 items-center gap-1.5 rounded-md bg-muted/50 px-1.5 py-0.5 text-left font-mono text-[11.5px] text-muted-foreground hover:text-foreground"
    >
      <span className="min-w-0 truncate">{text}</span>
      {copied ? (
        <CheckIcon className="size-3 shrink-0 text-success" />
      ) : (
        <CopyIcon className="size-3 shrink-0 opacity-0 group-hover:opacity-100" />
      )}
    </Pressable>
  )
}

function Row({ e, onDone }: { e: Effect; onDone: () => void }) {
  const [busy, setBusy] = useState(false)
  const done = async () => {
    setBusy(true)
    try {
      const r = await api.effectDone(e.id)
      toast.success(r.text)
      onDone()
    } catch (err) {
      toast.error(errorText(err))
    } finally {
      setBusy(false)
    }
  }
  const leftover = LEFTOVER.has(e.kind)
  return (
    <li
      className={cn("flex flex-col gap-1.5 px-4 py-3", !e.open && "opacity-70")}
    >
      <div className="flex min-w-0 items-center gap-3 text-[13px]">
        <Badge
          variant={leftover && e.open ? "default" : "outline"}
          className="w-32 shrink-0 justify-center text-[10px]"
          title={
            leftover
              ? "Keeps running or holding something until it's removed"
              : "Lasting: stays on purpose, but someone should know"
          }
        >
          {LABEL[e.kind] ?? e.kind}
        </Badge>
        <span className="min-w-0 flex-1 truncate" title={e.what}>
          <Ticks text={e.what} />
        </span>
        {e.unsure && (
          <span
            className="shrink-0 text-xs text-muted-foreground"
            title="The container engine or the database server didn't answer"
          >
            may be gone
          </span>
        )}
        {e.url && (
          <a
            href={e.url}
            target="_blank"
            rel="noreferrer"
            className="shrink-0 text-muted-foreground hover:text-foreground"
            aria-label="Open"
          >
            <ExternalLinkIcon className="size-3.5" />
          </a>
        )}
        {e.id.startsWith("job-") && (
          <Link
            to={`/jobs/${e.id}`}
            className="shrink-0 font-mono text-[11px] text-muted-foreground hover:text-foreground"
          >
            {e.id}
          </Link>
        )}
        <span className="w-16 shrink-0 text-right text-xs text-muted-foreground">
          {timeAgo(e.at)}
        </span>
        {e.open ? (
          <Button
            size="sm"
            variant="outline"
            className="h-7 shrink-0 text-xs"
            disabled={busy}
            onClick={done}
            title={
              e.id.startsWith("fx-")
                ? "Say it's handled. gittem doesn't run the undo command for you."
                : undefined
            }
          >
            {busy && <Loader2Icon className="size-3 animate-spin" />}
            {action(e)}
          </Button>
        ) : (
          <span className="w-24 shrink-0 text-right text-xs text-muted-foreground">
            {e.closed_at ? `closed ${timeAgo(e.closed_at)}` : "closed"}
          </span>
        )}
      </div>
      <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 pl-35 text-[11px] text-muted-foreground">
        {e.undo && e.open && <CopyCommand text={e.undo} />}
        {!e.open && e.closed_by && (
          <span className="min-w-0 truncate">
            by <Mono>{e.closed_by}</Mono>
          </span>
        )}
        {e.agent && (
          <span className="flex items-center gap-1">
            <BotIcon className="size-3" />
            {e.agent}
          </span>
        )}
        {e.session && (
          <span title={`Session ${e.session}`}>
            session <Mono>{e.session.slice(0, 8)}</Mono>
          </span>
        )}
        {e.cwd && (
          <span className="min-w-0 truncate font-mono" title={e.cwd}>
            {tail(e.cwd)}
          </span>
        )}
        {e.here && <span>this machine</span>}
      </div>
    </li>
  )
}

export function EffectsPage() {
  const projectId = useHub(currentProjectId)
  const version = useHub((s) => s.effectsVersion)
  const [show, setShow] = useState<"open" | "all">("open")
  const res = useApi(
    () => api.effects({ all: show === "all" }),
    [projectId, version, show]
  )
  const v = res.data
  const open = v?.effects.filter((e) => e.open) ?? []
  const closed = v?.effects.filter((e) => !e.open) ?? []
  const leftovers = open.filter((e) => LEFTOVER.has(e.kind))
  const lasting = open.filter((e) => !LEFTOVER.has(e.kind))
  const agents = new Set(open.map((e) => e.agent ?? e.session).filter(Boolean))

  return (
    <Page>
      <PageHeader
        title="Left behind"
        actions={
          <DocsLink path="reference/cli.md#gm-effects">
            What gets recorded
          </DocsLink>
        }
      />

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-3">
        <Stat
          label="Still running or holding"
          icon={FootprintsIcon}
          tone={leftovers.length > 0 ? "warning" : "default"}
          value={v ? num(leftovers.length) : "—"}
          hint="containers, servers, databases, watches, jobs…"
        />
        <Stat
          label="Lasting"
          value={v ? num(lasting.length) : "—"}
          hint="pull requests, installs, deploys, cloud changes"
        />
        <Stat
          label="Agents"
          icon={BotIcon}
          value={v ? num(agents.size) : "—"}
          hint="that left something here"
        />
      </div>

      <Tabs value={show} onValueChange={(x) => setShow(x as "open" | "all")}>
        <TabsList>
          <TabsTrigger value="open">Open</TabsTrigger>
          <TabsTrigger value="all">With what was undone</TabsTrigger>
        </TabsList>
      </Tabs>

      {res.error && !v && (
        <EmptyState icon={CircleAlertIcon} title="Couldn't load the ledger">
          {res.error}
        </EmptyState>
      )}

      {v && !v.effects.length && (
        <EmptyState icon={FootprintsIcon} title="Nothing left behind">
          When an agent starts a container, a server in the background, a
          database, a cluster or a watch, opens a pull request or installs
          something globally, it shows up here with the command that undoes it.
        </EmptyState>
      )}

      {leftovers.length > 0 && (
        <>
          <SectionTitle>Still there ({num(leftovers.length)})</SectionTitle>
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {leftovers.map((e) => (
              <Row key={e.id} e={e} onDone={res.reload} />
            ))}
          </ul>
        </>
      )}
      {lasting.length > 0 && (
        <>
          <SectionTitle>
            Made outside the repository ({num(lasting.length)})
          </SectionTitle>
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {lasting.map((e) => (
              <Row key={e.id} e={e} onDone={res.reload} />
            ))}
          </ul>
        </>
      )}
      {closed.length > 0 && (
        <>
          <SectionTitle>Undone or handled ({num(closed.length)})</SectionTitle>
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {closed.map((e) => (
              <Row key={e.id} e={e} onDone={res.reload} />
            ))}
          </ul>
        </>
      )}

      <SectionTitle className="mt-2">How this works</SectionTitle>
      <p className="max-w-3xl text-xs leading-relaxed text-muted-foreground">
        The context hooks read each shell command an agent runs and record what
        it leaves outside the repository, with the command that undoes it. A
        later command that runs the undo closes the entry, and so does finding
        that a container, worktree, branch or database is gone. The watches and
        jobs an agent started on this hub are listed while they run. At its
        first stop after leaving something running, the agent is asked once to
        clean up or to tell you what stays. Agents and the CLI read the same
        list with <Mono>effects</Mono> and <Mono>gm effects</Mono>.
      </p>
    </Page>
  )
}
