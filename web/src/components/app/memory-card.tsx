import { useState } from "react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type { HubMemory, ProjectMemory } from "@/api/types"
import { useApi } from "@/api/use-api"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Pressable } from "@/components/ui/pressable"
import { Progress } from "@/components/ui/progress"
import { Skeleton } from "@/components/ui/skeleton"
import { errorText } from "@/lib/errors"
import { mem } from "@/lib/format"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"

const SIZES = ["512 MB", "1 GB", "2 GB", "4 GB", "8 GB"]

function sizeMb(s: string): number {
  const [n, unit] = s.split(" ")
  return Number(n) * (unit === "GB" ? 1024 : 1)
}

const TEXT = {
  memory: "in memory",
  disk: "in memory, file text on disk",
} as const

function how(p: ProjectMemory): string {
  if (p.text) return TEXT[p.text]
  return p.asleep ? "unloaded until someone asks" : "not indexed yet"
}

function Setting({
  m,
  busy,
  set,
}: {
  m: HubMemory
  busy: boolean
  set: (setting: string) => void
}) {
  const [own, setOwn] = useState("")
  // More than half of the machine's memory is hardly meant.
  const sizes = SIZES.filter((s) => sizeMb(s) <= m.machine_mb / 2)
  return (
    <div className="flex flex-wrap items-center gap-2">
      <div
        role="group"
        aria-label="Memory gittem may use"
        className="flex flex-wrap gap-1 rounded-lg border p-0.5"
      >
        {["auto", ...sizes].map((s) => (
          <Pressable
            key={s}
            aria-pressed={m.setting === s}
            disabled={busy}
            onClick={() => set(s)}
            className={cn(
              "rounded-md px-2.5 py-1 text-xs",
              m.setting === s
                ? "bg-muted font-medium text-foreground"
                : "text-muted-foreground hover:text-foreground"
            )}
          >
            {s === "auto" ? "Auto" : s}
          </Pressable>
        ))}
      </div>
      <form
        className="flex items-center gap-1"
        onSubmit={(e) => {
          e.preventDefault()
          if (own.trim()) set(own.trim())
        }}
      >
        <Input
          aria-label="Another amount"
          placeholder="3 GB or 10%"
          value={own}
          onChange={(e) => setOwn(e.target.value)}
          className="h-7 w-28 text-xs"
        />
        <Button
          type="submit"
          size="sm"
          variant="outline"
          disabled={busy || own.trim() === ""}
        >
          Set
        </Button>
      </form>
    </div>
  )
}

/** How much of its machine's memory the hub may take, and how it keeps to it. */
export function MemoryCard() {
  const changed = useHub((s) => s.resourcesVersion)
  const turn = Math.floor(useNow(15_000) / 15_000)
  const { data: m, error, reload } = useApi(api.memory, [changed, turn])
  const [busy, setBusy] = useState(false)

  async function set(setting: string) {
    setBusy(true)
    try {
      const v = await api.setMemory(setting)
      toast.success(`gittem may use ${mem(v.allowed_mb)} on this machine`)
      reload()
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card size="sm">
      <CardHeader>
        <CardTitle>Memory</CardTitle>
        <CardDescription>
          How much the hub may use on this machine. Over it, gittem moves code
          to disk, then unloads projects nobody uses. Answers stay the same.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex min-h-36 flex-col gap-3 text-sm">
        {m ? (
          <>
            <Setting m={m} busy={busy} set={(s) => void set(s)} />
            <div className="flex flex-col gap-1.5">
              <div className="flex flex-wrap justify-between gap-x-4 text-xs">
                <span>
                  Using {mem(m.used_mb)} of {mem(m.allowed_mb)}
                  {m.setting === "auto" && ", chosen by gittem"}
                </span>
                <span className="text-muted-foreground">
                  this machine has {mem(m.machine_mb)}
                </span>
              </div>
              <Progress
                aria-label="Memory the hub uses of what it may"
                value={Math.min(100, (m.used_mb / m.allowed_mb) * 100)}
              />
            </div>
            {m.over && (
              <p role="status" className="text-xs text-destructive">
                The projects in use need more than this, and there is nothing
                left to move out of memory.
              </p>
            )}
            {m.error && (
              <p role="status" className="text-xs text-destructive">
                The setting can't be read, so gittem chooses: {m.error}
              </p>
            )}
            <ul className="flex flex-col gap-1 text-xs">
              {m.projects.map((p) => (
                <li key={p.id} className="flex justify-between gap-4">
                  <span className="truncate font-mono">{p.name}</span>
                  <span className="shrink-0 text-muted-foreground">
                    {how(p)}
                  </span>
                </li>
              ))}
            </ul>
          </>
        ) : error ? (
          <p className="text-xs text-destructive">{error}</p>
        ) : (
          <Skeleton className="h-36" />
        )}
      </CardContent>
    </Card>
  )
}
