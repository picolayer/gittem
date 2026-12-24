import { useState } from "react"
import {
  BlocksIcon,
  CircleAlertIcon,
  Loader2Icon,
  ShieldAlertIcon,
  ShieldCheckIcon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type { Extension, ExtensionLogEntry } from "@/api/types"
import { useApi } from "@/api/use-api"
import {
  DocsLink,
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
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

function TrustBadge({ e }: { e: Extension }) {
  switch (e.state) {
    case "trusted":
      return (
        <Badge variant="outline" className="border-success/40 text-success">
          trusted
        </Badge>
      )
    case "changed":
      return (
        <Badge variant="outline" className="border-warning/40 text-warning">
          changed since you trusted it
        </Badge>
      )
    case "invalid":
      return <Badge variant="destructive">manifest has problems</Badge>
    default:
      return <Badge variant="secondary">not trusted</Badge>
  }
}

function ProcessBadge({ e }: { e: Extension }) {
  const p = e.process
  if (!p || p.state === "stopped") return null
  if (p.state === "crashed") return <Badge variant="destructive">crashed</Badge>
  return (
    <Badge variant="outline" className="gap-1">
      {p.state === "starting" && (
        <Loader2Icon className="size-3 animate-spin" />
      )}
      {p.state}
    </Badge>
  )
}

/** Which version runs, in a sentence. */
function runs(e: Extension): string {
  if (!e.runs) {
    if (e.state === "invalid")
      return "Nothing runs until the manifest is fixed."
    return e.state === "changed"
      ? "Nothing runs until you trust the change."
      : "Nothing runs until you trust it."
  }
  if (e.state === "trusted")
    return "Starts when one of its tools is called, and stops when idle."
  return `Version ${e.runs.version} runs meanwhile, as merged on the default branch.`
}

function Permissions({ e }: { e: Extension }) {
  return (
    <ul className="flex flex-col divide-y rounded-lg border">
      {e.permissions?.map((p) => (
        <li
          key={p.kind}
          className="flex flex-wrap items-baseline gap-x-3 gap-y-0.5 px-3 py-2"
        >
          <span className="w-16 shrink-0 text-muted-foreground">{p.kind}</span>
          <Mono className="min-w-0 break-words">{p.asks}</Mono>
          <span
            className={
              p.enforced
                ? "text-xs text-muted-foreground"
                : "text-xs text-warning"
            }
          >
            {p.enforced ? "Enforced" : "Not enforced"}: {p.note}
          </span>
        </li>
      ))}
    </ul>
  )
}

function Changes({ e }: { e: Extension }) {
  const c = e.changes
  if (!c) return null
  const files = [
    ...c.changed.map((f) => `changed ${f}`),
    ...c.added.map((f) => `added ${f}`),
    ...c.removed.map((f) => `removed ${f}`),
  ]
  return (
    <div className="flex flex-col gap-1.5 text-sm">
      <div className="text-xs font-medium text-muted-foreground">
        Changed since you trusted it
      </div>
      <ul className="flex max-h-48 flex-col gap-1 overflow-auto rounded-lg border px-3 py-2">
        {c.manifest.map((m) => (
          <li key={m.what} className="break-words">
            {m.what}:{" "}
            <Mono className="text-muted-foreground line-through">
              {m.before}
            </Mono>{" "}
            <Mono>{m.after}</Mono>
          </li>
        ))}
        {files.map((f) => (
          <li key={f} className="break-all">
            <Mono>{f}</Mono>
          </li>
        ))}
      </ul>
    </div>
  )
}

function TrustButton({
  e,
  note,
  onDone,
}: {
  e: Extension
  note: string
  onDone: () => void
}) {
  // The version shown when the dialog opened: what is trusted is what was read.
  const [shown, setShown] = useState<Extension | null>(null)
  const [busy, setBusy] = useState(false)
  const trust = async () => {
    if (!shown?.hash) return
    setBusy(true)
    try {
      await api.trustExtension(shown.id, shown.hash)
      setShown(null)
    } catch (err) {
      toast.error("Couldn't trust it", { description: errorText(err) })
    } finally {
      setBusy(false)
      onDone()
    }
  }
  return (
    <>
      <Button size="sm" onClick={() => setShown(e)}>
        <ShieldCheckIcon />
        {e.state === "changed" ? "Review the change" : "Review and trust"}
      </Button>
      <Dialog
        open={shown !== null}
        onOpenChange={(o) => !busy && !o && setShown(null)}
      >
        <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-2xl">
          {shown && (
            <>
              <DialogHeader>
                <DialogTitle>
                  Let {shown.id} {shown.version} run?
                </DialogTitle>
                <DialogDescription>
                  Read its code first: {num(shown.files ?? 0)}{" "}
                  {shown.files === 1 ? "file" : "files"} in{" "}
                  <Mono>.gittem/extensions/{shown.id}</Mono>. When a file
                  changes, gittem asks you again.
                </DialogDescription>
              </DialogHeader>
              <Changes e={shown} />
              <div className="flex flex-col gap-1.5 text-sm">
                <div className="text-xs font-medium text-muted-foreground">
                  Runs
                </div>
                <div className="rounded-lg border px-3 py-2 break-all">
                  {[...(shown.build ?? []), shown.command ?? ""].map((c, i) => (
                    <div key={i}>
                      <Mono>{c}</Mono>
                    </div>
                  ))}
                </div>
              </div>
              <div className="flex flex-col gap-1.5 text-sm">
                <div className="text-xs font-medium text-muted-foreground">
                  Asks for
                </div>
                <Permissions e={shown} />
                {shown.approval && shown.approval.length > 0 && (
                  <p>
                    Asks you each time an agent calls{" "}
                    <Mono>{shown.approval.join(", ")}</Mono>.
                  </p>
                )}
                {shown.hooks?.map((h) => (
                  <p key={h.on + h.tool}>
                    Runs <Mono>{h.tool}</Mono> on <Mono>{h.on}</Mono> without
                    asking.
                  </p>
                ))}
              </div>
              <Alert>
                <ShieldAlertIcon />
                <AlertTitle>Not sandboxed</AlertTitle>
                <AlertDescription>{note}</AlertDescription>
              </Alert>
              <DialogFooter>
                <Button
                  variant="outline"
                  disabled={busy}
                  onClick={() => setShown(null)}
                >
                  Cancel
                </Button>
                <Button disabled={busy} onClick={trust}>
                  {busy && <Loader2Icon className="animate-spin" />}
                  Trust this version
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>
    </>
  )
}

function Tools({ e }: { e: Extension }) {
  if (!e.runs) return null
  return (
    <div>
      <div className="mb-1.5 text-xs font-medium text-muted-foreground">
        Tools
      </div>
      {e.tools ? (
        <ul className="flex flex-col divide-y rounded-lg border">
          {e.tools.map((t) => (
            <li
              key={t.name}
              className="flex flex-wrap items-baseline gap-x-3 gap-y-1 px-3 py-2"
            >
              <Mono>
                {e.id}.{t.name}
              </Mono>
              {t.approval && (
                <Badge variant="outline">
                  you approve an agent&apos;s call
                </Badge>
              )}
              <span className="min-w-0 basis-full text-muted-foreground">
                {t.description}
              </span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-muted-foreground">
          Known once it has started for the first time.
        </p>
      )}
    </div>
  )
}

function ExtensionCard({
  e,
  note,
  onDone,
}: {
  e: Extension
  note: string
  onDone: () => void
}) {
  const [busy, setBusy] = useState(false)
  const untrust = async () => {
    setBusy(true)
    try {
      await api.untrustExtension(e.id)
    } catch (err) {
      toast.error(errorText(err))
    } finally {
      setBusy(false)
      onDone()
    }
  }
  return (
    <Card>
      <CardHeader className="flex flex-row items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-1">
          <CardTitle className="flex flex-wrap items-center gap-2">
            <BlocksIcon className="size-4 text-muted-foreground" />
            {e.id}
            {e.version && (
              <span className="font-normal text-muted-foreground">
                {e.version}
              </span>
            )}
            <TrustBadge e={e} />
            <ProcessBadge e={e} />
          </CardTitle>
          <CardDescription>
            {e.description && <span>{e.description}. </span>}
            {runs(e)}
          </CardDescription>
        </div>
        <div className="flex shrink-0 gap-2">
          {(e.state === "new" || e.state === "changed") && (
            <TrustButton e={e} note={note} onDone={onDone} />
          )}
          {e.trusted_at !== null && (
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={untrust}
            >
              Stop trusting
            </Button>
          )}
        </div>
      </CardHeader>
      <CardContent className="flex flex-col gap-4 text-sm">
        {e.problems && (
          <ul className="flex flex-col gap-1">
            {e.problems.map((p) => (
              <li key={p.field + p.problem} className="text-destructive">
                {p.field && <Mono>{p.field}: </Mono>}
                {p.problem}
              </li>
            ))}
          </ul>
        )}
        {e.process?.state === "crashed" && (
          <Alert variant="destructive">
            <CircleAlertIcon />
            <AlertTitle>It doesn&apos;t run</AlertTitle>
            <AlertDescription className="break-words">
              {e.process.error}. The next call tries again.
            </AlertDescription>
          </Alert>
        )}
        <Tools e={e} />
        {e.hooks && e.hooks.length > 0 && (
          <div>
            <div className="mb-1.5 text-xs font-medium text-muted-foreground">
              Called on events
            </div>
            <ul className="flex flex-col gap-1">
              {e.hooks.map((h) => (
                <li key={h.on + h.tool}>
                  <Mono>{h.on}</Mono> calls <Mono>{h.tool}</Mono>
                </li>
              ))}
            </ul>
          </div>
        )}
        {e.permissions && (
          <div>
            <div className="mb-1.5 text-xs font-medium text-muted-foreground">
              Asks for
            </div>
            <Permissions e={e} />
          </div>
        )}
      </CardContent>
    </Card>
  )
}

function Calls({ log }: { log: ExtensionLogEntry[] }) {
  const now = useNow(30_000)
  return (
    <section className="flex flex-col gap-3">
      <SectionTitle>Recent calls</SectionTitle>
      {log.length === 0 ? (
        <p className="text-sm text-muted-foreground">No calls yet.</p>
      ) : (
        <ul className="flex flex-col divide-y rounded-lg border text-sm">
          {log.map((l, i) => (
            <li
              key={`${l.at}-${i}`}
              className="flex flex-wrap items-baseline gap-x-3 gap-y-0.5 px-3 py-2"
            >
              <span className="w-24 shrink-0 text-xs text-muted-foreground">
                {timeAgo(l.at, now)}
              </span>
              <span className="w-40 shrink-0 truncate">{l.who}</span>
              <Mono className="min-w-0 flex-1 break-words">
                {l.extension}.{l.action}({l.args.join(", ")})
              </Mono>
              <span
                className={l.outcome === "ok" ? "text-success" : "text-warning"}
              >
                {l.outcome}
              </span>
              <span className="w-16 text-right text-xs text-muted-foreground tabular-nums">
                {l.ms > 0 && duration(l.ms)}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}

export function ExtensionsPage() {
  const version = useHub((s) => s.extensionsVersion)
  const settings = useHub((s) => s.settingsVersion)
  const res = useApi(() => api.extensions(), [version, settings])
  const log = useApi(() => api.extensionLog(), [version])
  const list = res.data?.extensions ?? []
  return (
    <Page>
      <PageHeader
        title="Extensions"
        actions={
          <DocsLink path="guide/extensions.md">How extensions work</DocsLink>
        }
      />
      {res.error && !res.data && (
        <EmptyState icon={CircleAlertIcon} title="Couldn't load extensions">
          {res.error}
        </EmptyState>
      )}
      {res.data && list.length === 0 && (
        <EmptyState icon={BlocksIcon} title="No extensions in this project">
          Plug in a tool your team already has: a dashboard, an internal API, a
          script. Agents, the command line and this page then use it the same
          way. <Mono>gm ext new bookshop.orders</Mono> makes one to start from.
        </EmptyState>
      )}
      {list.map((e) => (
        <ExtensionCard
          key={e.id}
          e={e}
          note={res.data?.note ?? ""}
          onDone={res.reload}
        />
      ))}
      {list.length > 0 && log.data && <Calls log={log.data} />}
    </Page>
  )
}
