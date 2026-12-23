import { WorkflowIcon } from "lucide-react"

import { api } from "@/api/client"
import type { Generator } from "@/api/types"
import { useApi } from "@/api/use-api"
import { Mono, SectionTitle } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"

const STATE = {
  current: { label: "up to date", variant: "outline" },
  needed: { label: "to run", variant: "secondary" },
  cannot: { label: "not run by gittem", variant: "outline" },
} as const

const files = (paths: string[]) =>
  paths.slice(0, 3).join(", ") +
  (paths.length > 3 ? ` and ${paths.length - 3} more` : "")

/** The first line of a longer script stands for it. */
const brief = (run: string) => {
  const [first, ...rest] = run.trim().split("\n")
  return rest.length > 0 ? `${first} …` : first
}

function Row({ g }: { g: Generator }) {
  const state = STATE[g.status]
  return (
    <li className="flex min-w-0 flex-col gap-1 px-4 py-2.5">
      <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-1">
        <span className="text-sm font-medium">{g.name}</span>
        <Mono className="min-w-0 text-[12px] break-all">{brief(g.run)}</Mono>
        <Badge variant={state.variant} className="ml-auto">
          {state.label}
        </Badge>
      </div>
      {g.outputs.length > 0 && (
        <p className="font-mono text-[11px] break-all text-muted-foreground">
          {files(g.inputs)} → {files(g.outputs)}
        </p>
      )}
      {(g.why || g.after.length > 0) && (
        <p className="text-xs text-muted-foreground">
          {[g.why, g.after.length > 0 && `runs after ${g.after.join(", ")}`]
            .filter(Boolean)
            .join(" · ")}
        </p>
      )}
    </li>
  )
}

/** The generators `gm generate` runs, in order; nothing in a project without any. */
export function Generators({
  projectId,
  nonce,
}: {
  projectId: string | null
  nonce: number
}) {
  const res = useApi(() => api.generators(projectId), [projectId, nonce])
  const { generators = [], error } = res.data ?? {}
  if (generators.length === 0 && !error) return null
  return (
    <div data-slot="generators" className="flex flex-col gap-3">
      <SectionTitle>
        <WorkflowIcon className="size-3.5" /> Generated code ·{" "}
        {generators.length}
      </SectionTitle>
      <p className="-mt-1 text-xs text-muted-foreground">
        <Mono>gm generate</Mono> runs the ones a change needs, in this order.
        Agents use the <Mono>generate</Mono> tool instead of editing what they
        write.
      </p>
      {error && <p className="text-sm text-destructive">{error}</p>}
      {generators.length > 0 && (
        <ul className="flex flex-col divide-y rounded-xl border bg-card">
          {generators.map((g) => (
            <Row key={g.name} g={g} />
          ))}
        </ul>
      )}
    </div>
  )
}
