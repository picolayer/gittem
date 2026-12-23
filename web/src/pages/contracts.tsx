import { useState } from "react"
import {
  CheckIcon,
  CircleHelpIcon,
  FileJson2Icon,
  Loader2Icon,
  OctagonAlertIcon,
  RefreshCwIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type {
  ContractChange,
  ContractFormat,
  ContractUser,
  ContractWork,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import { LoadError } from "@/components/app/load-error"
import {
  DocsLink,
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
} from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { cn } from "@/lib/utils"

const FORMAT: Record<ContractFormat, string> = {
  open_api: "OpenAPI",
  async_api: "AsyncAPI",
  json_schema: "JSON Schema",
  graphql: "GraphQL",
  protobuf: "protobuf",
  route: "Route in code",
}

/** What a file's size counts. */
const UNIT: Record<ContractFormat, string> = {
  open_api: "operations",
  async_api: "channels",
  json_schema: "fields",
  graphql: "types",
  protobuf: "messages and calls",
  route: "routes",
}

const BREAKS: Record<ContractChange["breaks"], string> = {
  readers: "breaks readers",
  writers: "breaks callers that send it",
  both: "breaks readers and callers",
}

/** Contract files listed before the rest are one press away. */
const SHOWN = 50

function Users({ users }: { users: ContractUser[] }) {
  if (users.length === 0)
    return <>No user found in this repository; anyone outside it breaks.</>
  return (
    <>
      {users.some((u) => u.sure) ? "Used by " : "May be used by "}
      {users.slice(0, 6).map((u, i) => (
        <span key={`${u.worktree ?? ""}:${u.path}:${u.line}`}>
          {i > 0 && ", "}
          <Mono className="text-foreground">
            {u.path}:{u.line}
          </Mono>
          {u.worktree && ` (unmerged, in ${u.worktree})`}
        </span>
      ))}
      {users.length > 6 && ` and ${users.length - 6} more`}
    </>
  )
}

function ChangeRow({ c }: { c: ContractChange }) {
  const open = c.level === "breaking" && !c.accepted
  const Icon = c.accepted ? CheckIcon : open ? OctagonAlertIcon : CircleHelpIcon
  return (
    <li className="flex gap-3 px-4 py-3">
      <Icon
        className={cn(
          "mt-0.5 size-4 shrink-0",
          open ? "text-destructive" : "text-muted-foreground"
        )}
      />
      <div className="flex min-w-0 flex-1 flex-col gap-1 text-[13px]">
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <Mono className="font-medium break-all">{c.name}</Mono>
          <span className="break-words">{c.what}</span>
          <Badge variant="outline">
            {c.accepted
              ? "meant"
              : c.level === "unclear"
                ? "may break someone"
                : BREAKS[c.breaks]}
          </Badge>
        </div>
        <div className="text-xs break-all text-muted-foreground">
          {FORMAT[c.format]} · {c.path}
          {c.line != null && `:${c.line}`}
          {c.reach?.length ? ` · in ${c.reach.slice(0, 3).join(", ")}` : ""}
          {(c.reach?.length ?? 0) > 3 && ` and ${c.reach!.length - 3} more`}
        </div>
        {open && (
          <>
            <div className="text-xs break-words text-muted-foreground">
              <Users users={c.users} />
            </div>
            <div className="text-xs">Instead: {c.fix}</div>
          </>
        )}
        {c.accepted && (
          <div className="text-xs text-muted-foreground">
            Accepted in {c.accepted}
          </div>
        )}
      </div>
    </li>
  )
}

function Work({ w }: { w: ContractWork }) {
  const breaking = w.changes.filter(
    (c) => c.level === "breaking" && !c.accepted
  ).length
  return (
    <div data-slot="contract-work" className="flex flex-col gap-2">
      <SectionTitle
        right={
          <span className="text-xs text-muted-foreground">
            {breaking > 0 ? `${breaking} breaking` : "nothing sure to break"}
            {w.base && ` · against ${w.base}`}
          </span>
        }
      >
        {w.label}
      </SectionTitle>
      {w.changes.length > 0 && (
        <ul className="flex flex-col divide-y rounded-xl border bg-card">
          {w.changes.slice(0, 100).map((c) => (
            <ChangeRow key={`${c.path}:${c.name}:${c.what}`} c={c} />
          ))}
        </ul>
      )}
      {w.changes.length > 100 && (
        <p className="text-xs text-muted-foreground">
          And {w.changes.length - 100} more: <Mono>gm check --json</Mono> has
          them all.
        </p>
      )}
      {w.notes.map((n) => (
        <p key={n} className="text-xs text-muted-foreground">
          {n}
        </p>
      ))}
    </div>
  )
}

export function ContractsPage() {
  const projectId = useHub(currentProjectId)
  const [nonce, setNonce] = useState(0)
  const [all, setAll] = useState(false)
  const res = useApi(() => api.contracts(projectId), [projectId, nonce])
  const r =
    res.data && res.data.project === (projectId ?? res.data.project)
      ? res.data
      : null
  const files = r?.contracts ?? []

  return (
    <Page>
      <PageHeader
        title="Contracts & APIs"
        actions={
          <>
            <DocsLink path="guide/checks.md#breaking-changes-to-contracts">
              Breaking changes
            </DocsLink>
            <Button
              size="sm"
              variant="outline"
              onClick={() => setNonce((n) => n + 1)}
              disabled={res.loading}
            >
              <RefreshCwIcon /> Check again
            </Button>
          </>
        }
      />
      {res.error && (
        <LoadError
          what="the contracts"
          error={res.error}
          onRetry={() => setNonce((n) => n + 1)}
        />
      )}
      {!r && !res.error && (
        <div className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2Icon className="size-4 animate-spin" /> Comparing contracts…
        </div>
      )}
      {r?.work.map((w) => (
        <Work key={w.path} w={w} />
      ))}
      {r && r.work.length === 0 && (
        <EmptyState icon={CheckIcon} title="No contract is being broken">
          When a worktree changes an API, a schema, an event or a route in a way
          that breaks someone, it shows here with who that is. Agents hear it
          right after the edit.
        </EmptyState>
      )}
      {files.length > 0 && (
        <div className="flex flex-col gap-2">
          <SectionTitle>
            <FileJson2Icon className="size-3.5" /> Contract files ·{" "}
            {files.length}
          </SectionTitle>
          <ul className="flex flex-col divide-y rounded-xl border bg-card">
            {(all ? files : files.slice(0, SHOWN)).map((f) => (
              <li
                key={f.path}
                className="flex flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2 text-[13px]"
              >
                <Mono className="min-w-0 flex-1 break-all">{f.path}</Mono>
                <span className="text-xs text-muted-foreground">
                  {FORMAT[f.format]} · {f.size} {UNIT[f.format]}
                </span>
              </li>
            ))}
          </ul>
          {files.length > SHOWN && !all && (
            <Button
              size="sm"
              variant="outline"
              className="self-start"
              onClick={() => setAll(true)}
            >
              Show all {files.length}
            </Button>
          )}
        </div>
      )}
    </Page>
  )
}
