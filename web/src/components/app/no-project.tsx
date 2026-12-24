import { useState } from "react"
import { FolderPlusIcon, RefreshCwIcon, Trash2Icon } from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import {
  AddProjectDialog,
  AddProjectForm,
} from "@/components/app/add-project-dialog"
import { CopyBlock } from "@/components/app/copy"
import { DocsLink, Mono, Page, PageHeader } from "@/components/app/page"
import { useCurrentProject } from "@/components/app/projects"
import { Button } from "@/components/ui/button"
import { Card, CardContent } from "@/components/ui/card"
import { errorText, showError } from "@/lib/errors"
import { timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"

/** Every project page on a hub without projects. */
export function AddFirstProject() {
  return (
    <Page className="max-w-2xl">
      <PageHeader
        title="Add your first project"
        actions={<DocsLink path="guide/getting-started.md">Docs</DocsLink>}
      />
      <p className="text-sm text-muted-foreground">
        A project is a repository on the hub's machine. gittem reads it in place
        and never changes or moves its files.
      </p>
      <Card>
        <CardContent>
          <AddProjectForm />
        </CardContent>
      </Card>
      <CopyBlock
        label="or in a terminal, in the repository's folder"
        text="gm up"
      />
    </Page>
  )
}

/** Every page of a project the hub can't read, as after its folder was moved or deleted. */
export function ProjectInError() {
  const p = useCurrentProject()
  const now = useNow(30_000)
  const [busy, setBusy] = useState(false)
  const [adding, setAdding] = useState(false)
  if (!p) return null

  const check = async () => {
    setBusy(true)
    try {
      // The page goes away with the event that it's there again.
      await api.reindexProject(p.id)
    } catch (e) {
      toast.error(p.gone ? "Still not there" : "Still can't read it", {
        description: errorText(e),
      })
    } finally {
      setBusy(false)
    }
  }
  const remove = async () => {
    setBusy(true)
    try {
      await api.removeProject(p.id)
      toast(`Removed ${p.name} from gittem`)
    } catch (e) {
      showError("Couldn't remove the project", e)
      setBusy(false)
    }
  }

  return (
    <Page className="max-w-2xl">
      <PageHeader
        title={p.gone ? "Project folder not found" : "Can't read the project"}
      />
      <Card>
        <CardContent className="flex flex-col gap-4 text-sm">
          <dl className="grid grid-cols-[5rem_1fr] gap-x-3 gap-y-1.5">
            <dt className="text-muted-foreground">Project</dt>
            <dd className="font-medium break-words">{p.name}</dd>
            <dt className="text-muted-foreground">Folder</dt>
            <dd className="min-w-0">
              <Mono className="break-all">{p.path}</Mono>
            </dd>
            {!p.gone && (
              <>
                <dt className="text-muted-foreground">Problem</dt>
                <dd className="break-words">{p.error}</dd>
              </>
            )}
            {p.error_at && (
              <>
                <dt className="text-muted-foreground">Noticed</dt>
                <dd>{timeAgo(p.error_at, now)}</dd>
              </>
            )}
          </dl>
          {p.gone && (
            <p className="text-muted-foreground">
              It was moved or deleted, or its drive isn't connected. If you
              moved it, add the new folder and remove this project. Removing it
              only takes it off this hub.
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            <Button size="sm" disabled={busy} onClick={() => void check()}>
              <RefreshCwIcon /> Check again
            </Button>
            {p.gone && (
              <Button
                size="sm"
                variant="outline"
                onClick={() => setAdding(true)}
              >
                <FolderPlusIcon /> Add the new folder
              </Button>
            )}
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void remove()}
            >
              <Trash2Icon /> Remove project
            </Button>
          </div>
        </CardContent>
      </Card>
      <AddProjectDialog open={adding} onOpenChange={setAdding} />
    </Page>
  )
}
