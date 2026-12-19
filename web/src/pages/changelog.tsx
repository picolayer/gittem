import { NotebookPenIcon } from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import { useApi } from "@/api/use-api"
import { ChangelogCheck, EntryLine } from "@/components/app/changelog-check"
import {
  DocsLink,
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import { num } from "@/lib/format"

// The order CHANGELOG.md lists them in (Keep a Changelog).
const ORDER = ["added", "changed", "deprecated", "removed", "fixed", "security"]

export function ChangelogPage() {
  const projectId = useHub(currentProjectId)
  const res = useApi(() => api.changelog(), [projectId])
  const v = res.data
  const es = v?.pending.entries ?? []
  const types = [...new Set(es.map((e) => e.type))].sort(
    (a, b) =>
      (ORDER.indexOf(a) + 1 || 99) - (ORDER.indexOf(b) + 1 || 99) ||
      a.localeCompare(b)
  )
  const breaking = es.filter((e) => e.breaking).length
  return (
    <Page>
      <PageHeader
        title="Changelog"
        actions={
          <DocsLink path="guide/changelog.md">How entries work</DocsLink>
        }
      />
      {res.error && !v && (
        <p className="text-sm text-destructive">{res.error}</p>
      )}
      <div className="grid gap-4 sm:grid-cols-3">
        <Stat
          label="Waiting for release"
          icon={NotebookPenIcon}
          value={v ? num(es.length) : "—"}
          hint="entries in .gittem/changes/"
        />
        <Stat
          label="Next version"
          value={v ? (v.pending.bump === "none" ? "—" : v.pending.bump) : "—"}
          hint={breaking ? `${breaking} breaking` : "from the entries' types"}
          tone={breaking ? "warning" : "default"}
        />
        <Stat
          label="This checkout"
          value={!v?.check ? "—" : v.check.ok ? "ok" : "needs an entry"}
          tone={v?.check && !v.check.ok ? "warning" : "default"}
          hint="its change against the base"
        />
      </div>

      {v && (
        <section className="flex flex-col gap-2">
          <SectionTitle>This checkout's change</SectionTitle>
          <ChangelogCheck view={v} />
        </section>
      )}

      {v && !es.length && (
        <EmptyState icon={NotebookPenIcon} title="Nothing waiting">
          A change users would notice adds an entry with{" "}
          <Mono>gm changelog add</Mono> (or the <Mono>changelog</Mono> MCP
          tool); a release turns the entries into CHANGELOG.md.
        </EmptyState>
      )}
      {types.map((t) => (
        <section key={t} className="flex flex-col gap-2">
          <SectionTitle>
            {t.charAt(0).toUpperCase() + t.slice(1)} ·{" "}
            {num(es.filter((e) => e.type === t).length)}
          </SectionTitle>
          <ul className="flex flex-col gap-2 rounded-xl border bg-card px-4 py-3">
            {es
              .filter((e) => e.type === t)
              .map((e) => (
                <li key={e.id} className="flex flex-col gap-0.5">
                  <EntryLine e={e} grouped />
                  <Mono className="text-[11px] text-muted-foreground">
                    .gittem/changes/{e.id}.md
                  </Mono>
                </li>
              ))}
          </ul>
        </section>
      ))}
      {v?.pending.invalid.map((b) => (
        <p key={b} className="text-xs text-destructive">
          {b}
        </p>
      ))}
    </Page>
  )
}
