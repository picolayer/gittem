import { useState } from "react"
import { CircleAlertIcon } from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import type { BuildCache } from "@/api/types"
import { useApi } from "@/api/use-api"
import { DocsLink, SectionTitle } from "@/components/app/page"
import { Ticks } from "@/components/app/ticks"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Switch } from "@/components/ui/switch"
import { errorText } from "@/lib/errors"
import { disk, duration, num } from "@/lib/format"

const STATE = {
  on: "shared",
  "per-worktree": "one per worktree",
  off: "off",
  "not-installed": "not installed",
} as const

/** Size, hits and time saved, as far as they are known. */
function facts(c: BuildCache): string {
  const out: string[] = []
  const n = c.counts
  const all = n ? n.hits + n.misses : 0
  if (n && all > 0)
    out.push(
      `${num(n.hits)} of ${num(all)} compiles from the cache (${Math.floor((100 * n.hits) / all)} %)`
    )
  if (n?.saved_ms && n.saved_ms >= 1000)
    out.push(`about ${duration(n.saved_ms)} of compiling saved`)
  if (c.bytes !== undefined) {
    const limit = c.limit ? ` of at most ${disk(c.limit / 2 ** 20)}` : ""
    out.push(`${disk(c.bytes / 2 ** 20)}${limit} on disk`)
  }
  return out.join(" · ")
}

function Row({ c, onDone }: { c: BuildCache; onDone: () => void }) {
  const [busy, setBusy] = useState(false)
  const set = async (on: boolean) => {
    setBusy(true)
    try {
      await api.switchBuildCache(c.tool, on)
      toast.success(`${c.tool} is ${on ? "on" : "off"}`)
      onDone()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusy(false)
    }
  }
  const on = c.state === "on"
  const known = facts(c)
  // The switch does what the command would.
  const fix = c.managed && c.fix?.startsWith("gm ") ? undefined : c.fix
  return (
    <li className="flex items-start justify-between gap-4 px-4 py-3">
      <div className="flex min-w-0 flex-col gap-1">
        <div className="flex flex-wrap items-center gap-2 font-medium">
          {c.title}
          <Badge
            variant="outline"
            className={on ? "border-success/40 text-success" : undefined}
          >
            {STATE[c.state]}
          </Badge>
          <span className="text-xs font-normal text-muted-foreground">
            {c.keeps}
          </span>
        </div>
        <p className="text-muted-foreground">
          <Ticks text={c.why} />
        </p>
        {fix && (
          <p>
            <Ticks text={fix} />
          </p>
        )}
        {known && (
          <p className="text-xs text-muted-foreground tabular-nums">{known}</p>
        )}
      </div>
      {c.managed && (on || c.fix?.startsWith("gm ")) && (
        <Switch
          aria-label={`Use ${c.title}`}
          checked={on}
          disabled={busy}
          onCheckedChange={set}
        />
      )}
    </li>
  )
}

/** The compile and package caches of the current project's tools, shared between worktrees. */
export function BuildCachesSection({ version }: { version: number }) {
  const res = useApi(() => api.buildCaches(), [version], { needsProject: true })
  const v = res.data
  if (res.error && !v)
    return (
      <Alert variant="destructive">
        <CircleAlertIcon />
        <AlertTitle>Couldn't load the build caches</AlertTitle>
        <AlertDescription>{res.error}</AlertDescription>
      </Alert>
    )
  if (!v || (v.caches.length === 0 && !v.config_error)) return null
  return (
    <section className="flex flex-col gap-3">
      <div className="flex items-center justify-between gap-3">
        <SectionTitle className="mt-2">Build caches</SectionTitle>
        <DocsLink path="guide/build-caches.md">About build caches</DocsLink>
      </div>
      {v.config_error && (
        <Alert variant="destructive">
          <CircleAlertIcon />
          <AlertTitle>The build cache settings have an error</AlertTitle>
          <AlertDescription>
            {v.config_error}. gittem's compile caches are off until it's fixed.
          </AlertDescription>
        </Alert>
      )}
      <ul className="flex flex-col divide-y rounded-lg border text-sm">
        {v.caches.map((c) => (
          <Row key={c.tool} c={c} onDone={res.reload} />
        ))}
      </ul>
    </section>
  )
}
