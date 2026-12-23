import { useEffect, useState } from "react"
import { BlocksIcon, KeyRoundIcon } from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type { SecretRequest } from "@/api/types"
import { Mono } from "@/components/app/page"
import { Button } from "@/components/ui/button"
import { errorText } from "@/lib/errors"
import { num } from "@/lib/format"

/** What agents asked for and what is approved, over all projects. */
export function useSecretRequests(): SecretRequest[] {
  const version = useHub((s) => s.approvalsVersion)
  const reconnects = useHub((s) => s.reconnectVersion)
  const [list, setList] = useState<SecretRequest[]>([])
  useEffect(() => {
    let current = true
    // Older hubs don't have this: nothing to show then.
    api.secretRequests().then(
      (l) => current && setList(l),
      () => current && setList([])
    )
    return () => {
      current = false
    }
  }, [version, reconnects])
  return list
}

export async function answerRequest(r: SecretRequest, approve: boolean) {
  try {
    await api.answerSecretRequest(r.id, r.project, approve)
  } catch (e) {
    toast.error("Couldn't answer the request", { description: errorText(e) })
  }
}

/** What an agent asks for, with its command, and the answers. */
export function RequestRow({ request: r }: { request: SecretRequest }) {
  const project = useHub((s) => s.projects[r.project]?.name ?? r.project)
  // More than fits in the box: what a command does last mustn't go unnoticed.
  const lines = r.command.split("\n").length
  const long = r.command.length > 400 || lines > 6
  return (
    <div
      role="alert"
      className="flex flex-wrap items-start gap-x-4 gap-y-2 border-b border-warning/40 bg-warning/10 px-4 py-2 text-sm"
    >
      {r.tool ? (
        <BlocksIcon className="mt-1 size-4 shrink-0 text-warning" />
      ) : (
        <KeyRoundIcon className="mt-1 size-4 shrink-0 text-warning" />
      )}
      <div className="min-w-0 flex-1">
        <div>
          <bdi className="font-medium">{r.who}</bdi> asks to{" "}
          {r.tool ? "call" : "use"}{" "}
          <bdi>
            <Mono>{r.names.join(", ")}</Mono>
          </bdi>{" "}
          {!r.tool && `(${r.stage}) `}in {project}
          {r.tool
            ? ", an extension's tool, once"
            : r.every === "run"
              ? " for this command"
              : " until its session ends"}
        </div>
        <div
          dir="ltr"
          className="mt-0.5 max-h-48 overflow-auto break-all whitespace-pre-wrap text-muted-foreground"
        >
          <Mono>{r.command}</Mono>
        </div>
        {long && (
          <div className="text-xs text-warning">
            {num(r.command.length)} characters in {num(lines)}{" "}
            {lines === 1 ? "line" : "lines"}: scroll to the end before you
            answer.
          </div>
        )}
        <div className="text-xs break-all text-muted-foreground">
          in {r.folder}
        </div>
      </div>
      <div className="flex gap-2">
        <Button size="sm" onClick={() => answerRequest(r, true)}>
          Allow
        </Button>
        <Button
          size="sm"
          variant="outline"
          onClick={() => answerRequest(r, false)}
        >
          Refuse
        </Button>
      </div>
    </div>
  )
}

/** Above every page: an agent's command is waiting for the answer. */
export function SecretRequests() {
  const waiting = useSecretRequests().filter((r) => r.waiting)
  return waiting.map((r) => <RequestRow key={r.id} request={r} />)
}
