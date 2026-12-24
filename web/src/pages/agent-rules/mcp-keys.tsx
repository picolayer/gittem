import { useState } from "react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import { useApi } from "@/api/use-api"
import { CopyBlock } from "@/components/app/copy"
import { Mono } from "@/components/app/page"
import { Button } from "@/components/ui/button"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { errorText } from "@/lib/errors"
import { timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"

/** Agents on other machines that read code from this hub, by the key each one has. */
export function McpKeys() {
  const version = useHub((s) => s.mcpKeysVersion)
  const { data, error, reload } = useApi(() => api.mcpKeys(), [version])
  const [busy, setBusy] = useState<string | null>(null)
  const now = useNow(10000)
  const revoke = async (id: string) => {
    setBusy(id)
    try {
      await api.revokeMcpKey(id)
    } catch (err) {
      toast.error(errorText(err))
    } finally {
      setBusy(null)
      reload()
    }
  }
  return (
    <section className="flex flex-col gap-3">
      <div>
        <h2 className="text-sm font-medium">Agents on other machines</h2>
        <p className="mt-0.5 text-[13px] text-muted-foreground">
          An agent in a container or on another machine can read this hub's code
          at <Mono>{data?.address ?? "/mcp"}</Mono> with a key of its own. It
          can't change anything or run commands.
        </p>
      </div>
      {error && <p className="text-[13px] text-destructive">{error}</p>}
      {data && data.keys.length > 0 && (
        <div className="gm-scroll overflow-x-auto rounded-xl border bg-card">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Key for</TableHead>
                <TableHead>Opens</TableHead>
                <TableHead>Made</TableHead>
                <TableHead>Last used</TableHead>
                <TableHead />
              </TableRow>
            </TableHeader>
            <TableBody>
              {data.keys.map((k) => (
                <TableRow key={k.id}>
                  <TableCell className="font-medium">{k.name}</TableCell>
                  <TableCell>
                    {k.projects?.join(", ") ?? "every project"}
                  </TableCell>
                  <TableCell>{timeAgo(k.created_at, now)}</TableCell>
                  <TableCell>
                    {k.used_at
                      ? timeAgo(k.used_at, now)
                      : "not since the hub started"}
                  </TableCell>
                  <TableCell className="text-right">
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={busy === k.id}
                      onClick={() => revoke(k.id)}
                      aria-label={`Revoke the key for ${k.name}`}
                    >
                      Revoke
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      )}
      <CopyBlock
        label="Make a key, on the hub's machine"
        text="gm hub key add <machine> --project <project id>"
      />
    </section>
  )
}
