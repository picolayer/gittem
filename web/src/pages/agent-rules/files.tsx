import { useState } from "react"
import { ChevronRightIcon, FileTextIcon } from "lucide-react"
import type { RuleFile, RulesReport } from "@/api/types"
import { EmptyState, SectionTitle } from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { cn } from "@/lib/utils"
import { EnforcedBadge } from "./shared"
import { Pressable } from "@/components/ui/pressable"

function FileRow({ f }: { f: RuleFile }) {
  const [open, setOpen] = useState(false)
  return (
    <div className="flex flex-col">
      <Pressable
        onClick={() => setOpen((o) => !o)}
        className="flex items-center gap-3 px-4 py-2.5 text-left transition-colors hover:bg-muted/40"
        aria-expanded={open}
      >
        <ChevronRightIcon
          className={cn(
            "size-3.5 shrink-0 text-muted-foreground transition-transform",
            open && "rotate-90"
          )}
        />
        <FileTextIcon className="size-4 shrink-0 text-muted-foreground" />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="truncate font-mono text-[13px]">{f.path}</span>
            <span className="text-xs text-muted-foreground">
              {f.kind_label}
            </span>
            {f.symlink_to && (
              <Badge variant="outline" className="text-[10px]">
                symlink → {f.symlink_to}
              </Badge>
            )}
            {f.is_pointer && !f.symlink_to && (
              <Badge variant="outline" className="text-[10px]">
                pointer
              </Badge>
            )}
            {f.personal && (
              <Badge variant="outline" className="text-[10px]">
                personal
              </Badge>
            )}
            {f.on_demand && (
              <Badge variant="outline" className="text-[10px]">
                on demand
              </Badge>
            )}
            {f.applies_to && (
              <Badge variant="outline" className="font-mono text-[10px]">
                {f.applies_to}
              </Badge>
            )}
          </div>
          {f.description && (
            <div className="truncate text-xs text-muted-foreground">
              {f.description}
            </div>
          )}
        </div>
        <span className="shrink-0 font-mono text-xs text-muted-foreground tabular-nums">
          {f.rules.length} rules · {f.lines} lines
        </span>
      </Pressable>
      {open && (
        <div className="grid gap-3 border-t bg-muted/20 px-4 py-3 lg:grid-cols-2">
          <div className="flex min-w-0 flex-col gap-1.5">
            <div className="text-xs font-medium text-muted-foreground">
              Extracted rules
            </div>
            {f.rules.length === 0 && (
              <div className="text-xs text-muted-foreground">
                No rule-like lines.
              </div>
            )}
            <ul className="flex flex-col gap-1 text-[13px]">
              {f.rules.map((r) => (
                <li key={r.line} className="flex items-start gap-2">
                  <span className="w-8 shrink-0 text-right font-mono text-[11px] text-muted-foreground tabular-nums">
                    {r.line}
                  </span>
                  <span className="min-w-0 break-words">{r.text}</span>
                  <EnforcedBadge ids={r.enforced_by ?? []} />
                </li>
              ))}
            </ul>
          </div>
          <div className="flex min-w-0 flex-col gap-1.5">
            <div className="text-xs font-medium text-muted-foreground">
              File
            </div>
            <pre className="gm-scroll max-h-80 overflow-auto rounded-lg border bg-background p-3 font-mono text-[12px] leading-relaxed whitespace-pre-wrap">
              {f.content ?? "(too large to show)"}
            </pre>
          </div>
        </div>
      )}
    </div>
  )
}

export function FilesByAgent({ rules }: { rules: RulesReport }) {
  if (rules.files.length === 0) {
    return (
      <EmptyState icon={FileTextIcon} title="No agent instruction files">
        No CLAUDE.md, AGENTS.md, .cursor/rules, Copilot or other agent files
        were found in this project.
      </EmptyState>
    )
  }
  const byPath = new Map(rules.files.map((f) => [f.path, f]))
  const groups = rules.agents.filter((a) => a.files.length > 0)
  return (
    <div className="flex flex-col gap-5">
      {groups.map((a) => (
        <div key={a.id} className="flex flex-col gap-2">
          <SectionTitle
            right={
              a.note ? (
                <span className="text-xs text-muted-foreground">{a.note}</span>
              ) : undefined
            }
          >
            {a.name} · {a.files.length} file{a.files.length === 1 ? "" : "s"}
          </SectionTitle>
          <div className="flex flex-col divide-y overflow-hidden rounded-xl border bg-card">
            {a.files.map((p) => {
              const f = byPath.get(p)
              return f ? <FileRow key={p} f={f} /> : null
            })}
          </div>
        </div>
      ))}
    </div>
  )
}
