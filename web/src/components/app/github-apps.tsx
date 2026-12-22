import { useState } from "react"
import { ExternalLinkIcon } from "lucide-react"
import { toast } from "sonner"

import { api, ApiError } from "@/api/client"
import type { GithubApp } from "@/api/types"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { errorText, showError } from "@/lib/errors"

function RemoveApp({
  app,
  onRemoved,
}: {
  app: GithubApp
  onRemoved: () => void
}) {
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState(false)
  const remove = async () => {
    setBusy(true)
    try {
      await api.githubAppRemove(app.id)
      setOpen(false)
      toast.success(`Disconnected ${app.name}`)
      onRemoved()
    } catch (e) {
      showError(`Couldn't disconnect ${app.name}`, e)
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <Button size="xs" variant="ghost" onClick={() => setOpen(true)}>
        Disconnect
      </Button>
      <Dialog open={open} onOpenChange={(o) => !busy && setOpen(o)}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Disconnect {app.name}?</DialogTitle>
          </DialogHeader>
          <p className="text-sm text-muted-foreground">
            This hub deletes the app's key and reads GitHub with your sign-in
            again. The app itself stays on GitHub until you{" "}
            <a
              href={app.settings_url}
              target="_blank"
              rel="noreferrer"
              className="underline"
            >
              delete it there
            </a>
            .
          </p>
          <DialogFooter>
            <Button
              variant="outline"
              disabled={busy}
              onClick={() => setOpen(false)}
            >
              Cancel
            </Button>
            <Button
              variant="destructive"
              disabled={busy}
              onClick={() => void remove()}
            >
              Disconnect
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  )
}

/** The GitHub Apps this hub reads with, and making one. */
export function GithubApps({
  apps,
  onChange,
}: {
  apps: GithubApp[]
  onChange: () => void
}) {
  const [busy, setBusy] = useState(false)
  /** Why the owner's second app needs a person to say so. */
  const [extra, setExtra] = useState<string | null>(null)
  const connect = async (more: boolean) => {
    setBusy(true)
    try {
      const { url } = await api.githubAppNew(more)
      // GitHub sends the browser back here once the app is installed.
      window.location.assign(url)
    } catch (e) {
      setBusy(false)
      if (e instanceof ApiError && e.status === 409 && !more)
        setExtra(errorText(e))
      else showError("Couldn't start connecting an app", e)
    }
  }
  return (
    <div className="flex flex-col gap-2">
      {apps.map((a) => (
        <div
          key={a.id}
          className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg border px-3 py-2"
        >
          <span className="font-medium">{a.name}</span>
          <span className="text-xs text-muted-foreground">
            {a.installed === null
              ? "GitHub couldn't be asked about it"
              : a.installed
                ? `connected for ${a.owner}`
                : "not installed on any repository yet"}
          </span>
          <span className="ml-auto flex items-center gap-1">
            <Button
              size="xs"
              variant={a.installed === false ? "outline" : "ghost"}
              nativeButton={false}
              render={
                <a href={a.install_url} target="_blank" rel="noreferrer" />
              }
            >
              {a.installed === false ? "Install" : "Repositories"}
              <ExternalLinkIcon />
            </Button>
            <RemoveApp app={a} onRemoved={onChange} />
          </span>
        </div>
      ))}
      {apps.length === 0 && (
        <p className="text-xs text-muted-foreground">
          A GitHub App gives this hub a limit of its own, apart from your
          sign-in's, on the repositories you pick. It can only read, and its key
          stays on this machine.
        </p>
      )}
      <div>
        <Button
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={() => void connect(false)}
        >
          {apps.length ? "Connect another app" : "Connect a GitHub App"}
        </Button>
      </div>
      <Dialog
        open={extra !== null}
        onOpenChange={(o) => !o && !busy && setExtra(null)}
      >
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Make an extra app?</DialogTitle>
          </DialogHeader>
          <p className="text-sm text-muted-foreground">{extra}.</p>
          <DialogFooter>
            <Button
              variant="outline"
              disabled={busy}
              onClick={() => setExtra(null)}
            >
              Cancel
            </Button>
            <Button disabled={busy} onClick={() => void connect(true)}>
              Make an extra app
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
