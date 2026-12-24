import { useState } from "react"
import { useSearchParams } from "react-router"
import {
  Loader2Icon,
  PlayIcon,
  RotateCwIcon,
  ScrollTextIcon,
  SquareIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type { LocalServiceStatus, LocalServicesView } from "@/api/types"
import { useApi } from "@/api/use-api"
import { DocsLink, Mono, SectionTitle } from "@/components/app/page"
import { LoadError } from "@/components/app/load-error"
import { StatusDot } from "@/components/app/status"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Pressable } from "@/components/ui/pressable"
import { LogView } from "@/components/app/log-view"
import { useFollowedLog } from "@/components/app/use-followed-log"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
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

const folder = (path: string) => path.split("/").at(-1) ?? path

/** A checkout's local services (`gittem.toml`): run, stop, follow output. The address names the
 * checkout (none: the project's folder) and the service whose output is open. */
export function LocalServices() {
  const project = useHub(currentProjectId)
  const [params, setParams] = useSearchParams()
  const checkout = params.get("checkout") ?? undefined
  const open = params.get("service")
  const show = (at: string | undefined, service: string | null) => {
    const next = new URLSearchParams(params)
    for (const [k, v] of [
      ["checkout", at],
      ["service", service],
    ] as const) {
      if (v) next.set(k, v)
      else next.delete(k)
    }
    setParams(next, { replace: true })
  }
  const version = useHub((s) => s.localServicesVersion)
  const settings = useHub((s) => s.settingsVersion)
  const { data, error, reload } = useApi(
    () => api.localServices(checkout),
    [project, version, settings, checkout]
  )
  const [busy, setBusy] = useState<string | null>(null)

  if (!data)
    return error ? (
      <div className="flex flex-col items-start gap-2">
        <LoadError what="local services" error={error} onRetry={reload} />
        {checkout && (
          <Button
            size="sm"
            variant="outline"
            onClick={() => show(undefined, null)}
          >
            Show the project's folder
          </Button>
        )}
      </div>
    ) : null
  const elsewhere = <Elsewhere v={data} onShow={show} />
  const select = (
    <CheckoutSelect value={data.checkout} onChange={(c) => show(c, null)} />
  )
  if (!data.configured && !data.error)
    return (
      <div className="flex flex-col gap-2">
        <div className="flex items-center gap-2 text-sm text-muted-foreground">
          {checkout && select}
          {checkout
            ? "No local services declared in this checkout."
            : "No local services declared for this project."}
          <DocsLink path="guide/local-services.md">Add them</DocsLink>
        </div>
        {elsewhere}
      </div>
    )

  const act = async (name: string, action: "start" | "stop" | "restart") => {
    setBusy(`${name}:${action}`)
    try {
      await api.localServiceAction(name, action, checkout)
      if (action !== "stop") show(checkout, name)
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
          <span className="flex items-center gap-2 text-xs text-muted-foreground">
            {select}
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
                  onClick={() => show(checkout, open === name ? null : name)}
                >
                  <ScrollTextIcon />
                </Button>
              </div>
            </div>
            {open === name && (
              <div className="h-72 border-t p-3">
                <Output
                  key={`${data.checkout}:${name}`}
                  name={name}
                  checkout={data.checkout}
                  running={live(s.state)}
                />
              </div>
            )}
          </div>
        ))}
      </div>
      {elsewhere}
    </section>
  )
}

/** The project's services in its other checkouts that run, or failed: a click shows them. */
function Elsewhere({
  v,
  onShow,
}: {
  v: LocalServicesView
  onShow: (checkout: string, service: string) => void
}) {
  if (v.elsewhere.length === 0) return null
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
      In other checkouts:
      {v.elsewhere.map((s) => (
        <Pressable
          key={`${s.checkout}:${s.name}`}
          title={`Show it, with its output, in ${s.checkout}`}
          className="flex items-center gap-1.5 hover:text-foreground"
          onClick={() => onShow(s.checkout, s.name)}
        >
          <StatusDot label={null} tone={TONE[s.state]} />
          <span className="font-medium text-foreground">{s.name}</span>
          {s.state}
          {s.exit_code != null && !live(s.state)
            ? ` (exit ${s.exit_code})`
            : ""}
          {" in "}
          <Mono>{folder(s.checkout)}</Mono>
        </Pressable>
      ))}
    </div>
  )
}

/** Which of the project's checkouts the services are of. */
function CheckoutSelect({
  value,
  onChange,
}: {
  value: string
  onChange: (checkout: string) => void
}) {
  const worktrees = useHub((s) => s.worktrees)
  const all = Object.values(worktrees).filter((w) => !w.prunable)
  if (all.length < 2 && all.some((w) => w.path === value)) return null
  const names = new Map(all.map((w) => [w.path, w.branch ?? folder(w.path)]))
  if (!names.has(value)) names.set(value, folder(value))
  return (
    <Select value={value} onValueChange={(v) => v && onChange(v)}>
      <SelectTrigger size="sm" aria-label="Checkout">
        <SelectValue>{(v: string) => names.get(v) ?? folder(v)}</SelectValue>
      </SelectTrigger>
      <SelectContent>
        {[...names].map(([path, name]) => (
          <SelectItem key={path} value={path}>
            {name}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

/** A service's output, followed while it is open. */
function Output({
  name,
  checkout,
  running,
}: {
  name: string
  checkout: string
  running: boolean
}) {
  const lines = useFollowedLog(`${checkout}:${name}`, (since) =>
    api.localServiceLogs(name, since, 25, checkout)
  )
  return (
    <div className={cn("h-full [&>div]:min-h-0")}>
      <LogView lines={lines} running={running} />
    </div>
  )
}
