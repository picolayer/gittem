import { useState } from "react"
import {
  BotIcon,
  CircleAlertIcon,
  ContainerIcon,
  Loader2Icon,
  PlayIcon,
  PowerIcon,
  SquareIcon,
  TimerIcon,
  UserIcon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type { Resource, ResourceLease } from "@/api/types"
import { useApi } from "@/api/use-api"
import { BuildCachesSection } from "@/components/app/build-caches"
import { CopyBlock } from "@/components/app/copy"
import {
  DocsLink,
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { errorText } from "@/lib/errors"
import { duration, num, timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"

const EXAMPLE = `# ~/.gittem/resources.yaml
idle_minutes: 15          # how long a session may go without using one
resources:
  docker:
    manage: auto          # auto | always | never
  postgres:               # one of your own
    start: brew services start postgresql@17
    stop: brew services stop postgresql@17
    ready: pg_isready -q
    commands: [psql]`

function minutes(m: number): string {
  return Number.isInteger(m) ? `${m} min` : duration(m * 60_000)
}

function State({ r }: { r: Resource }) {
  if (r.starting_since)
    return (
      <Badge variant="outline" className="gap-1">
        <Loader2Icon className="size-3 animate-spin" />
        starting
      </Badge>
    )
  if (r.running === true)
    return (
      <Badge variant="outline" className="border-success/40 text-success">
        running
      </Badge>
    )
  if (r.running === false) return <Badge variant="secondary">stopped</Badge>
  return <Badge variant="outline">not checked</Badge>
}

/** What gittem does with it, in a sentence. */
function how(r: Resource): string {
  if (r.manage === "never")
    return "gittem doesn't start or stop it here (manage: never)."
  if (!r.can_start) return "gittem can't start or stop it on this machine."
  if (r.manage === "always")
    return `gittem starts it when an agent's command needs it, and stops it when no session has used it for ${minutes(r.idle_minutes)}, whoever started it.`
  return `gittem starts it when an agent's command needs it, and stops what it started when no session has used it for ${minutes(r.idle_minutes)}.`
}

function who(l: ResourceLease): string {
  if (l.owner === "cli") return "You, from the CLI"
  if (l.owner === "gui") return "You, from here"
  const project = l.project ? ` in ${l.project}` : ""
  return `${l.agent ?? "Agent"} session ${l.owner.slice(0, 8)}${project}`
}

function StopButton({ r, onDone }: { r: Resource; onDone: () => void }) {
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState(false)
  const stop = async () => {
    setBusy(true)
    try {
      const res = await api.resourceAction(r.name, "stop")
      toast.success(res.text)
      setOpen(false)
      onDone()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <Button size="sm" variant="outline" onClick={() => setOpen(true)}>
        <SquareIcon />
        Stop
      </Button>
      <Dialog open={open} onOpenChange={(o) => !busy && setOpen(o)}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Stop {r.title}?</DialogTitle>
            <DialogDescription>
              Everything running in it stops too.
              {r.leases.length > 0 &&
                ` ${num(r.leases.length)} ${r.leases.length === 1 ? "session uses" : "sessions use"} it now; their next command that needs it starts it again.`}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button variant="destructive" disabled={busy} onClick={stop}>
              {busy && <Loader2Icon className="animate-spin" />}
              Stop it
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  )
}

function ResourceCard({ r, onDone }: { r: Resource; onDone: () => void }) {
  const now = useNow(10_000)
  const [starting, setStarting] = useState(false)
  const start = async () => {
    setStarting(true)
    try {
      const res = await api.resourceAction(r.name, "start")
      toast.success(res.text)
      onDone()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setStarting(false)
    }
  }
  const owner = r.started_by_gittem
    ? `Started by gittem ${timeAgo(r.started_by_gittem, now)}`
    : r.running && r.manage === "auto" && r.can_start
      ? "Started outside gittem, so gittem doesn't stop it"
      : null
  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-1">
          <CardTitle className="flex flex-wrap items-center gap-2">
            <ContainerIcon className="size-4 text-muted-foreground" />
            {r.title}
            <State r={r} />
          </CardTitle>
          <CardDescription>
            {owner && <span>{owner}. </span>}
            {how(r)}
          </CardDescription>
        </div>
        <div className="flex shrink-0 gap-2">
          {r.can_start && r.running === false && !r.starting_since && (
            <Button
              size="sm"
              variant="outline"
              onClick={start}
              disabled={starting}
            >
              {starting ? (
                <Loader2Icon className="animate-spin" />
              ) : (
                <PlayIcon />
              )}
              Start
            </Button>
          )}
          {r.can_start && r.running && <StopButton r={r} onDone={onDone} />}
        </div>
      </CardHeader>
      <CardContent className="flex flex-col gap-4 text-sm">
        {r.kept.length > 0 && (
          <Alert>
            <CircleAlertIcon />
            <AlertTitle>Kept running</AlertTitle>
            <AlertDescription>
              {num(r.kept.length)}{" "}
              {r.kept.length === 1 ? "thing runs" : "things run"} in it that
              agents' commands didn't start, so gittem leaves it on. Stop it
              here if you don't need them.
            </AlertDescription>
          </Alert>
        )}
        <div>
          <div className="mb-1.5 text-xs font-medium text-muted-foreground">
            Used by
          </div>
          {r.leases.length === 0 ? (
            <p className="text-muted-foreground">No session uses it now.</p>
          ) : (
            <ul className="flex flex-col divide-y rounded-lg border">
              {r.leases.map((l) => (
                <li
                  key={l.owner}
                  className="flex flex-wrap items-center justify-between gap-2 px-3 py-2"
                >
                  <span className="flex min-w-0 items-center gap-2">
                    {l.owner === "cli" || l.owner === "gui" ? (
                      <UserIcon className="size-3.5 shrink-0 text-muted-foreground" />
                    ) : (
                      <BotIcon className="size-3.5 shrink-0 text-muted-foreground" />
                    )}
                    <span className="truncate">{who(l)}</span>
                  </span>
                  <span className="text-xs text-muted-foreground">
                    last used {timeAgo(l.last, now)} · lease ends{" "}
                    {l.ends_at > now
                      ? `in ${duration(l.ends_at - now)}`
                      : "now"}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
          <span>Needed by commands like</span>
          {r.commands.map((c) => (
            <Mono key={c}>{c}</Mono>
          ))}
        </div>
        {r.log.length > 0 && (
          <div>
            <div className="mb-1.5 text-xs font-medium text-muted-foreground">
              What gittem did
            </div>
            <ul className="flex flex-col gap-1 text-xs">
              {r.log.slice(0, 8).map((e, i) => (
                <li key={`${e.at}-${i}`} className="flex gap-3">
                  <span className="w-16 shrink-0 text-muted-foreground tabular-nums">
                    {timeAgo(e.at)}
                  </span>
                  <span>{e.what}</span>
                </li>
              ))}
            </ul>
          </div>
        )}
      </CardContent>
    </Card>
  )
}

export function ResourcesPage() {
  const version = useHub((s) => s.resourcesVersion)
  const res = useApi(() => api.resources(), [version])
  const v = res.data
  const list = v?.resources ?? []
  const running = list.filter((r) => r.running).length
  const byGittem = list.filter((r) => r.started_by_gittem).length
  const sessions = new Set(list.flatMap((r) => r.leases.map((l) => l.owner)))
    .size
  const ran = list.reduce((a, r) => a + r.ran_ms_24h, 0)

  return (
    <Page>
      <PageHeader
        title="Resources"
        actions={
          <DocsLink path="guide/resources.md">How resources work</DocsLink>
        }
      />

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Running"
          icon={PowerIcon}
          value={v ? num(running) : "—"}
          hint={v ? `of ${num(list.length)} on this machine` : undefined}
        />
        <Stat
          label="Started by gittem"
          value={v ? num(byGittem) : "—"}
          hint="stopped again when no session uses them"
        />
        <Stat
          label="Sessions using them"
          icon={BotIcon}
          value={v ? num(sessions) : "—"}
        />
        <Stat
          label="Ran for agents, last 24 h"
          icon={TimerIcon}
          value={v ? (ran ? duration(ran) : "none") : "—"}
          hint="instead of all day"
        />
      </div>

      {res.error && !v && (
        <EmptyState icon={CircleAlertIcon} title="Couldn't load resources">
          {res.error}
        </EmptyState>
      )}

      {v?.config_error && (
        <Alert variant="destructive">
          <CircleAlertIcon />
          <AlertTitle>The resources file has an error</AlertTitle>
          <AlertDescription>
            {v.config_error}. Its resources are left out until it's fixed.
          </AlertDescription>
        </Alert>
      )}

      {v && list.length === 0 && (
        <EmptyState icon={ContainerIcon} title="No resources on this machine">
          No container engine is installed (Docker Desktop, OrbStack, Colima or
          Rancher Desktop), and the resources file adds none.
        </EmptyState>
      )}

      <div className="flex flex-col gap-4">
        {list.map((r) => (
          <ResourceCard key={r.name} r={r} onDone={res.reload} />
        ))}
      </div>

      <BuildCachesSection version={version} />

      <SectionTitle className="mt-2">How this works</SectionTitle>
      <p className="max-w-3xl text-xs leading-relaxed text-muted-foreground">
        Before an agent runs a command that needs a resource (
        <Mono>docker</Mono>, <Mono>docker compose</Mono>, <Mono>kind</Mono>…),
        its hook asks the hub, which starts the resource if it isn't running.
        Each session that uses it holds a lease, renewed by everything the
        session does. When no lease is left, gittem stops the resource, but only
        if gittem started it, and only if nothing runs in it that agents'
        commands didn't start. A session that comes back gets it started again,
        and is told. Agents and the CLI read the same list with{" "}
        <Mono>resources</Mono> and <Mono>gm resources</Mono>. Settings and
        resources of your own go in{" "}
        <Mono>{v?.config_file ?? "~/.gittem/resources.yaml"}</Mono>:
      </p>
      <CopyBlock text={EXAMPLE} className="max-w-3xl" />
    </Page>
  )
}
