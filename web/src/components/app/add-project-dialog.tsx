import { useState } from "react"
import { FolderPlusIcon, Loader2Icon } from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { errorText } from "@/lib/errors"

export function AddProjectDialog({
  open,
  onOpenChange,
}: {
  open: boolean
  onOpenChange: (o: boolean) => void
}) {
  const hub = useHub((s) => s.hub)
  const upsertProject = useHub((s) => s.upsertProject)
  const setProject = useHub((s) => s.setProject)
  const [path, setPath] = useState("")
  const [name, setName] = useState("")
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const reset = () => {
    setPath("")
    setName("")
    setError(null)
  }

  const submit = async () => {
    if (busy) return
    if (!path.trim()) {
      setError("Enter the folder's path.")
      return
    }
    setBusy(true)
    setError(null)
    try {
      const p = await api.addProject({
        path: path.trim(),
        name: name.trim() || undefined,
      })
      upsertProject(p)
      setProject(p.id)
      onOpenChange(false)
      reset()
      toast.success(`Added ${p.name}`, {
        description:
          "Indexing in the background. The code pages switch to it now.",
      })
    } catch (e) {
      setError(errorText(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        onOpenChange(o)
        if (!o) reset()
      }}
    >
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>Add a project</DialogTitle>
          <DialogDescription>
            A repository folder gittem indexes and runs jobs for. gittem reads
            it in place and never changes or moves its files.
          </DialogDescription>
        </DialogHeader>
        <form
          className="flex flex-col gap-4"
          onSubmit={(e) => {
            e.preventDefault()
            void submit()
          }}
        >
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="project-path">Folder path</Label>
            <Input
              id="project-path"
              value={path}
              onChange={(e) => {
                setPath(e.target.value)
                setError(null)
              }}
              placeholder="/Users/you/code/my-app"
              className="font-mono"
              autoFocus
              autoComplete="off"
              spellCheck={false}
              aria-invalid={error ? true : undefined}
              aria-describedby="project-path-hint"
            />
            {error ? (
              <p
                id="project-path-hint"
                role="alert"
                className="text-xs text-destructive"
              >
                {error}
              </p>
            ) : (
              <p
                id="project-path-hint"
                className="text-xs text-muted-foreground"
              >
                An absolute path on the hub's machine
                {hub ? (
                  <>
                    {" "}
                    (<span className="font-medium">{hub.name}</span>)
                  </>
                ) : null}
                , not necessarily this computer.{" "}
                <span className="font-mono">~/</span> works too.
              </p>
            )}
          </div>
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="project-name">
              Name{" "}
              <span className="font-normal text-muted-foreground">
                (optional)
              </span>
            </Label>
            <Input
              id="project-name"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="Defaults to the folder name"
            />
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => onOpenChange(false)}
            >
              Cancel
            </Button>
            <Button type="submit" disabled={busy}>
              {busy ? (
                <Loader2Icon className="animate-spin" />
              ) : (
                <FolderPlusIcon />
              )}{" "}
              Add project
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
