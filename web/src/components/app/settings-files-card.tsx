import { api } from "@/api/client"
import { projectState, useHub } from "@/api/store"
import { useApi } from "@/api/use-api"
import { Mono } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { Skeleton } from "@/components/ui/skeleton"

function Older({ files }: { files: string[] }) {
  if (!files.length) return null
  return (
    <p className="text-xs text-muted-foreground">
      From an older gittem, and still read: {files.join(", ")}.{" "}
      <Mono>gm config migrate</Mono> moves them into one file.
    </p>
  )
}

function Problems({ items }: { items: string[] }) {
  return items.map((p) => (
    <p key={p} role="status" className="text-xs text-destructive">
      {p}
    </p>
  ))
}

/** Which settings files the project and this machine have, and what's wrong with them. */
export function SettingsFilesCard() {
  const version = useHub((s) => s.settingsVersion)
  const project = useHub(projectState)
  const { data: v, error } = useApi(api.settingsFiles, [version])
  return (
    <Card size="sm">
      <CardHeader>
        <CardTitle>Settings files</CardTitle>
        <CardDescription>
          The project's settings are committed for everyone. Yours are on this
          machine only.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex min-h-28 flex-col gap-4 text-sm">
        {v ? (
          <>
            <div className="flex flex-col gap-1.5">
              <span className="text-xs text-muted-foreground">Project</span>
              {project === "none" || project === "error" ? (
                <span className="text-muted-foreground">
                  {project === "none"
                    ? "No project yet."
                    : "The project's folder can't be read."}
                </span>
              ) : (
                <Mono>{v.file ?? "no gittem.toml yet"}</Mono>
              )}
              {v.sections.length > 0 && (
                <div className="flex flex-wrap gap-1">
                  {v.sections.map((s) => (
                    <Badge key={s} variant="secondary">
                      {s}
                    </Badge>
                  ))}
                </div>
              )}
              <Older files={v.old} />
              <Problems items={v.problems} />
            </div>
            <div className="flex flex-col gap-1.5">
              <span className="text-xs text-muted-foreground">Yours</span>
              <span className="break-all">
                <Mono>{v.user.file}</Mono>
                {!v.user.exists && (
                  <span className="text-xs text-muted-foreground">
                    {" "}
                    not there: the defaults
                  </span>
                )}
              </span>
              <Older files={v.user.old} />
              <Problems items={v.user.problems} />
            </div>
          </>
        ) : error ? (
          <p className="text-xs text-destructive">{error}</p>
        ) : (
          <Skeleton className="h-28" />
        )}
      </CardContent>
    </Card>
  )
}
