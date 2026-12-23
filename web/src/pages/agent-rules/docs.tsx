import { Link } from "react-router"
import { BookOpenIcon, CheckIcon } from "lucide-react"

import { api } from "@/api/client"
import { useApi } from "@/api/use-api"
import { EmptyState, Mono, SectionTitle } from "@/components/app/page"
import { num } from "@/lib/format"
import { fileHref } from "@/pages/code/shared"

const KIND: Record<string, string> = {
  path: "file or folder",
  command: "command",
  name: "name",
}

/** The architecture docs agents read, checked against the code: what they name that's gone,
 * and what they don't name at all. */
export function DocsTab({ projectId }: { projectId: string | null }) {
  const res = useApi(() => api.docsCheck(), [projectId])
  const r = res.data
  if (res.error && !r)
    return <p className="text-sm text-destructive">{res.error}</p>
  if (!r) return null
  if (!r.docs.length)
    return (
      <EmptyState icon={BookOpenIcon} title="No architecture docs">
        Architecture docs tell agents how the system fits together, and gittem
        checks what they name against the code. It looks for ARCHITECTURE.md,
        architecture/, docs/architecture/ and adr/; list others as{" "}
        <Mono>files</Mono> globs under <Mono>[docs]</Mono> in{" "}
        <Mono>gittem.toml</Mono>.
      </EmptyState>
    )
  return (
    <div className="flex flex-col gap-4">
      <p className="text-sm text-muted-foreground">
        {num(r.docs.length)} doc{r.docs.length === 1 ? "" : "s"} checked
        {r.records.length
          ? `, ${num(r.records.length)} more record a plan or a past moment and aren't`
          : ""}
        . {r.units ? `${num(r.units)} deployable units found in the code.` : ""}
      </p>
      <section className="flex flex-col gap-2">
        <SectionTitle>
          Names what isn't there · {num(r.broken.length)}
        </SectionTitle>
        {!r.broken.length ? (
          <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <CheckIcon className="size-3.5 text-success" /> Every file, command
            and name the docs mention exists.
          </p>
        ) : (
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {r.broken.map((b) => (
              <li
                key={`${b.doc}:${b.line}:${b.text}`}
                className="flex min-w-0 items-baseline gap-3 px-4 py-2 text-[13px]"
              >
                <Link
                  to={fileHref(b.doc, b.line)}
                  className="shrink-0 font-mono text-[12px] hover:underline"
                >
                  {b.doc}:{b.line}
                </Link>
                <span className="shrink-0 text-xs text-muted-foreground">
                  {KIND[b.kind] ?? b.kind}
                </span>
                <Mono className="min-w-0 truncate text-[12px]">{b.text}</Mono>
              </li>
            ))}
          </ul>
        )}
      </section>
      {r.undocumented.length > 0 && (
        <section className="flex flex-col gap-2">
          <SectionTitle>
            Units no doc names · {num(r.undocumented.length)}
          </SectionTitle>
          <ul className="flex flex-wrap gap-1.5">
            {r.undocumented.map((u) => (
              <li
                key={`${u.root}:${u.name}`}
                className="rounded-md border bg-card px-2 py-1 text-[12px]"
                title={`${u.root} · ${u.files} files`}
              >
                <span className="text-muted-foreground">{u.kind}</span>{" "}
                <span className="font-mono">{u.name}</span>
              </li>
            ))}
          </ul>
        </section>
      )}
      <p className="text-xs text-muted-foreground">
        Agents check the docs their change touches with{" "}
        <Mono>architecture_docs</Mono> (<Mono>gm docs check</Mono>);{" "}
        <Mono>gm docs check --fix</Mono> rewrites paths a rename broke.
      </p>
    </div>
  )
}
