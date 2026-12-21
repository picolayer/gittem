import { useEffect, useState } from "react"
import {
  Loader2Icon,
  PlayIcon,
  RotateCwIcon,
  ScrollTextIcon,
  SquareIcon,
} from "lucide-react"

import { api, withSignal } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type {
  JobLogLine,
  LocalServiceStatus,
  LocalServicesView,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import { DocsLink, Mono, SectionTitle } from "@/components/app/page"
import { LoadError } from "@/components/app/load-error"
import { StatusDot } from "@/components/app/status"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { LogView } from "@/components/app/log-view"
import { timeAgo } from "@/lib/format"
import { cn } from "@/lib/utils"
import { showError } from "@/lib/errors"

const TONE: Record<
  LocalServiceStatus["state"],
  "success" | "muted" | "warning" | "destructive" | "primary"
> = {
  ready: "success",
  running: "success",
  starting: "primary",
  stopping: "warning",
  restarting: "warning",
  stopped: "muted",
  exited: "muted",
  failed: "destructive",
}

const live = (s: LocalServiceStatus["state"]) =>
  s === "starting" ||
  s === "running" ||
  s === "ready" ||
  s === "stopping" ||
  s === "restarting"

/** This checkout's local services (`.gittem/services.yaml`): run, stop, follow output. */
export function LocalServices() {
  const project = useHub(currentProjectId)
  const version = useHub((s) => s.localServicesVersion)
  const { data, error, reload } = useApi(
    () => api.localServices(),
    [project, version]
  )
  const [open, setOpen] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)

  if (!data)
    return error ? (
      <LoadError what="local services" error={error} onRetry={reload} />
    ) : null
  if (!data.configured && !data.error)
    return (
      <div className="flex items-center gap-2 text-sm text-muted-foreground">
        No local services declared for this project.
        <DocsLink path="guide/local-services.md">Add them</DocsLink>
      </div>
    )

  const act = async (name: string, action: "start" | "stop" | "restart") => {
    setBusy(`${name}:${action}`)
    try {
      await api.localServiceAction(name, action)
      if (action !== "stop") setOpen(name)
    } catch (e) {
      showError(`Couldn't ${action} ${name}`, e)
    } finally {
      setBusy(null)
    }
  }

  return (
    <section className="flex flex-col gap-3">
      <SectionTitle
        right={
          <span className="text-xs text-muted-foreground">
            <Mono>{data.file}</Mono>
          </span>
        }
      >
        Local services
      </SectionTitle>
      {data.error && (
        <div className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-sm">
          {data.error}
        </div>
      )}
      <div className="divide-y rounded-xl border">
        {data.services.map(({ name, def, status: s }) => (
          <div key={name}>
            <div className="flex flex-wrap items-center gap-3 px-4 py-2.5">
              <StatusDot
                label={null}
                tone={TONE[s.state]}
                pulse={s.state === "starting" || s.state === "restarting"}
              />
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <span className="font-medium">{name}</span>
                  <span className="text-xs text-muted-foreground">
                    {s.state}
                    {s.exit_code != null && !live(s.state)
                      ? ` (exit ${s.exit_code})`
                      : ""}
                    {s.started_at && live(s.state)
                      ? ` · ${timeAgo(s.started_at)}`
                      : ""}
                    {s.restarts ? ` · started again ${s.restarts}×` : ""}
                  </span>
                </div>
                <div className="truncate font-mono text-xs text-muted-foreground">
                  {def.description ?? def.run}
                </div>
              </div>
              {s.port != null &&
                (s.state === "ready" ? (
                  <a
                    href={`http://localhost:${s.port}`}
                    target="_blank"
                    rel="noreferrer"
                    className="font-mono text-xs text-primary hover:underline"
                  >
                    localhost:{s.port}
                  </a>
                ) : (
                  <span className="font-mono text-xs text-muted-foreground">
                    :{s.port}
                  </span>
                ))}
              {def.stage && (
                <Badge variant="outline">{def.stage} secrets</Badge>
              )}
              {s.agent && live(s.state) && (
                <Badge variant="secondary">by {s.agent}</Badge>
              )}
              <div className="flex items-center gap-1">
                {live(s.state) ? (
                  <>
                    <Button
                      size="icon-sm"
                      variant="ghost"
                      title="Restart"
                      disabled={busy !== null}
                      onClick={() => void act(name, "restart")}
                    >
                      {busy === `${name}:restart` ? (
                        <Loader2Icon className="animate-spin" />
                      ) : (
                        <RotateCwIcon />
                      )}
                    </Button>
                    <Button
                      size="icon-sm"
                      variant="ghost"
                      title="Stop"
                      disabled={busy !== null}
                      onClick={() => void act(name, "stop")}
                    >
                      {busy === `${name}:stop` ? (
                        <Loader2Icon className="animate-spin" />
                      ) : (
                        <SquareIcon />
                      )}
                    </Button>
                  </>
                ) : (
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={busy !== null}
                    onClick={() => void act(name, "start")}
                  >
                    {busy === `${name}:start` ? (
                      <Loader2Icon className="animate-spin" />
                    ) : (
                      <PlayIcon />
                    )}
                    Start
                  </Button>
                )}
                <Button
                  size="icon-sm"
                  variant={open === name ? "secondary" : "ghost"}
                  title="Output"
                  disabled={s.log_lines === 0 && !live(s.state)}
                  onClick={() => setOpen(open === name ? null : name)}
                >
                  <ScrollTextIcon />
                </Button>
              </div>
            </div>
            {open === name && (
              <div className="h-72 border-t p-3">
                <Output key={name} name={name} running={live(s.state)} />
              </div>
            )}
          </div>
        ))}
      </div>
      <Elsewhere v={data} />
    </section>
  )
}

function Elsewhere({ v }: { v: LocalServicesView }) {
  if (v.elsewhere.length === 0) return null
  return (
    <div className="text-xs text-muted-foreground">
      Also running:{" "}
      {v.elsewhere.map((s, i) => (
        <span key={`${s.checkout}:${s.name}`}>
          {i > 0 && ", "}
          <span className="font-medium text-foreground">{s.name}</span> in{" "}
          <Mono>{s.checkout.split("/").slice(-1)[0]}</Mono>
        </span>
      ))}
    </div>
  )
}

/** Follows a service's output with long polls while it is open (keyed by name: a new
 * service starts empty). */
function Output({ name, running }: { name: string; running: boolean }) {
  const [lines, setLines] = useState<JobLogLine[]>([])
  useEffect(() => {
    const abort = new AbortController()
    const { signal } = abort
    let since = 0
    const loop = async () => {
      while (!signal.aborted) {
        try {
          // `wait` holds the connection: closing the output ends it.
          const r = await withSignal(signal, () =>
            api.localServiceLogs(name, since, 25)
          )
          if (signal.aborted) return
          if (r.lines.length) {
            const add = r.lines.map((l) => ({ ...l, ts: l.at }))
            setLines((prev) => [...prev, ...add].slice(-3000))
          }
          since = Math.max(since, r.seq)
          if (!since) await new Promise((res) => setTimeout(res, 1000))
        } catch {
          if (signal.aborted) return
          await new Promise((res) => setTimeout(res, 2000))
        }
      }
    }
    void loop()
    return () => {
      abort.abort()
    }
  }, [name])
  return (
    <div className={cn("h-full [&>div]:min-h-0")}>
      <LogView lines={lines} running={running} />
    </div>
  )
}
