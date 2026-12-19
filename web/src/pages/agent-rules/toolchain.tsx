import { WrenchIcon } from "lucide-react"

import { api } from "@/api/client"
import { useApi } from "@/api/use-api"
import { EmptyState, Mono, SectionTitle } from "@/components/app/page"
import { num } from "@/lib/format"
import { cn } from "@/lib/utils"

/** The type checkers and linters the hub runs on agents' changes, and where each came from. */
export function ToolchainTab({ projectId }: { projectId: string | null }) {
  const res = useApi(() => api.toolchain(), [projectId])
  const t = res.data
  if (res.error && !t)
    return <p className="text-sm text-destructive">{res.error}</p>
  if (!t) return null
  const langs = Object.entries(t.languages).sort((a, b) => b[1] - a[1])
  return (
    <div className="flex flex-col gap-3">
      <SectionTitle>
        Languages:{" "}
        {langs.map(([l, n]) => `${l} ${num(n)}`).join(" · ") || "none found"}
      </SectionTitle>
      {!t.tools.length ? (
        <EmptyState icon={WrenchIcon} title="No checkers found">
          gittem looks for each language's type checker and linter in the
          project and on this machine.
        </EmptyState>
      ) : (
        <div className="overflow-x-auto rounded-xl border bg-card">
          <table className="w-full text-[13px]">
            <thead className="text-left text-xs text-muted-foreground">
              <tr className="border-b">
                <th className="px-4 py-2 font-normal">Tool</th>
                <th className="px-3 py-2 font-normal">Job</th>
                <th className="px-3 py-2 font-normal">Language</th>
                <th className="px-3 py-2 font-normal">Found</th>
                <th className="px-4 py-2 font-normal">Where</th>
              </tr>
            </thead>
            <tbody className="divide-y">
              {t.tools.map((x) => (
                <tr key={`${x.tool}-${x.job}-${x.lang}`}>
                  <td className="px-4 py-2 font-mono text-[12px]">{x.tool}</td>
                  <td className="px-3 py-2 text-muted-foreground">{x.job}</td>
                  <td className="px-3 py-2 text-muted-foreground">{x.lang}</td>
                  <td className="px-3 py-2 text-muted-foreground">
                    {x.source}
                  </td>
                  <td
                    className={cn(
                      "max-w-96 truncate px-4 py-2 font-mono text-[11px]",
                      x.path ? "text-muted-foreground" : "text-warning"
                    )}
                    title={x.path ?? x.install}
                  >
                    {x.path ??
                      (x.install ? `missing: ${x.install}` : "missing")}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <p className="text-xs text-muted-foreground">
        After an agent edits, the hub runs these on the change and tells it the
        errors it introduced. Agents and the CLI read the same list with{" "}
        <Mono>project_tools</Mono> and <Mono>gm tools</Mono>.
      </p>
    </div>
  )
}
