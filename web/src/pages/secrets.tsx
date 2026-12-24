import { useMemo, useState } from "react"
import {
  AlertTriangleIcon,
  KeyRoundIcon,
  Loader2Icon,
  RefreshCwIcon,
} from "lucide-react"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type {
  SecretEvent,
  SecretPolicyFrom,
  SecretStage,
  SecretsView,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import {
  DocsLink,
  EmptyState,
  Mono,
  Page,
  PageHeader,
  Stat,
} from "@/components/app/page"
import {
  answerRequest,
  useSecretRequests,
} from "@/components/app/secret-requests"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { num, timeAgo } from "@/lib/format"
import { cn } from "@/lib/utils"
import { errorText } from "@/lib/errors"
import { Pressable } from "@/components/ui/pressable"

const KIND_LABEL: Record<string, string> = {
  stage: "Stage",
  shared: "Shared",
  personal: "Yours",
  cross: "From another stage",
  value: "Plain value",
  local: "This machine",
}

const policyLabel = (p: SecretPolicyFrom | null) =>
  !p
    ? "None"
    : typeof p === "object"
      ? `Reviewed (${p.Reviewed})`
      : p === "Trusted"
        ? "Trusted copy"
        : "Not reviewed"

export function SecretsPage() {
  const projectId = useHub(currentProjectId)
  const [version, setVersion] = useState(0)
  const used = useHub((s) => s.secretsVersion)
  const settings = useHub((s) => s.settingsVersion)
  const res = useApi(
    () => api.secrets(projectId),
    [projectId, version, used, settings]
  )
  const v = res.data

  return (
    <Page>
      <PageHeader
        title="Secrets"
        actions={<DocsLink path="guide/secrets.md">Docs</DocsLink>}
      />
      {!v ? (
        res.error ? (
          <EmptyState icon={KeyRoundIcon} title="Couldn't load secrets">
            {res.error}
          </EmptyState>
        ) : (
          <div className="flex items-center gap-2 text-sm text-muted-foreground">
            <Loader2Icon className="size-4 animate-spin" /> Loading secrets…
          </div>
        )
      ) : !v.configured && (v.stored?.length || v.policy_error) ? (
        <Unmanaged v={v} stages={v.stored ?? []} />
      ) : !v.configured ? (
        <EmptyState icon={KeyRoundIcon} title="No secrets set up here">
          Add <Mono>[secrets]</Mono> in <Mono>gittem.toml</Mono> to say where
          the project's secrets come from and what agents may use.{" "}
          <Mono>gm secrets import</Mono> proposes one from the script that
          writes your .env files today.{" "}
          <DocsLink path="guide/secrets.md">How</DocsLink>
        </EmptyState>
      ) : (
        <SecretsBody v={v} onChange={() => setVersion((x) => x + 1)} />
      )}
    </Page>
  )
}

function Warning({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex items-start gap-2 rounded-lg border border-warning/40 bg-warning/5 px-3 py-2 text-sm">
      <AlertTriangleIcon className="mt-0.5 size-4 shrink-0 text-warning" />
      <span className="min-w-0 break-words">{children}</span>
    </div>
  )
}

/** Synced from another checkout of this repo; this one has no policy, or one gm can't read. */
function Unmanaged({
  v,
  stages,
}: {
  v: Extract<SecretsView, { configured: false }>
  stages: SecretStage[]
}) {
  const [stage, setStage] = useState(stages[0]?.stage)
  const cur = stages.find((s) => s.stage === stage) ?? stages[0]
  return (
    <div className="flex flex-col gap-6">
      <Warning>
        {v.policy_error ? (
          `${v.policy_error}.`
        ) : (
          <>
            These were synced from another checkout of this repo. This checkout
            has no <Mono>[secrets]</Mono> in <Mono>gittem.toml</Mono>, so they
            can't be synced from here.{" "}
            <DocsLink path="guide/secrets.md">Add the policy</DocsLink>
          </>
        )}{" "}
        {v.agent_policy
          ? `Agents here work under another copy of the policy: ${policyLabel(v.agent_policy)}.`
          : "Agents get no secrets here."}
      </Warning>
      {cur && (
        <>
          <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
            <Stat
              label="On this machine"
              tone="primary"
              value={num(cur.names.length)}
              hint={`${cur.stage} names, encrypted`}
            />
            <Stat
              label="Last sync"
              value={cur.synced_at ? timeAgo(cur.synced_at) : "Never"}
            />
          </div>
          <section className="flex flex-col gap-3">
            {stages.length > 1 && (
              <div className="flex gap-1">
                {stages.map((s) => (
                  <Button
                    key={s.stage}
                    size="sm"
                    variant={s.stage === cur.stage ? "secondary" : "ghost"}
                    onClick={() => setStage(s.stage)}
                  >
                    {s.stage}
                  </Button>
                ))}
              </div>
            )}
            <NamesTable stage={cur} />
          </section>
        </>
      )}
    </div>
  )
}

function SecretsBody({
  v,
  onChange,
}: {
  v: Extract<SecretsView, { configured: true }>
  onChange: () => void
}) {
  const [stage, setStage] = useState(v.default_stage)
  const [syncing, setSyncing] = useState(false)
  const [syncError, setSyncError] = useState<string | null>(null)
  const cur = v.stages.find((s) => s.stage === stage) ?? v.stages[0]

  const sync = async () => {
    setSyncing(true)
    setSyncError(null)
    try {
      await api.syncSecrets(cur.stage)
      onChange()
    } catch (e) {
      setSyncError(errorText(e))
    } finally {
      setSyncing(false)
    }
  }

  const withheld = cur?.names.filter((n) => !n.agents).length ?? 0

  return (
    <div className="flex flex-col gap-6">
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="On this machine"
          tone="primary"
          value={
            cur && (cur.synced_at || cur.names.length)
              ? num(cur.names.length)
              : "—"
          }
          hint={`${cur?.stage ?? ""} names, encrypted`}
        />
        <Stat
          label="Last sync"
          value={cur?.synced_at ? timeAgo(cur.synced_at) : "Never"}
          hint={`from ${v.source.kind === "aws-secrets-manager" ? "AWS Secrets Manager" : v.source.kind}${v.source.profile ? ` (${v.source.profile})` : ""}`}
        />
        <Stat
          label="Agents"
          tone={v.agent_policy ? "success" : "warning"}
          value={
            v.agent_policy
              ? cur?.agents
                ? "Allowed"
                : "Not this stage"
              : "No access"
          }
          hint={
            v.agent_policy
              ? `${policyLabel(v.agent_policy)}${withheld ? ` · ${withheld} withheld` : ""}`
              : "no policy they can use"
          }
        />
        <Stat
          label="Key"
          value={
            v.keystore === "keychain"
              ? "Keychain"
              : v.keystore === "secret-service"
                ? "Secret Service"
                : "Key file"
          }
          hint={
            v.keystore === "keychain"
              ? "macOS keychain"
              : v.keystore === "secret-service"
                ? "GNOME Keyring, KWallet or similar"
                : "~/.gittem/secrets/store.key (0600)"
          }
        />
      </div>

      {v.agent_policy_error && <Warning>{v.agent_policy_error}</Warning>}
      {v.policy_warnings.map((w) => (
        <Warning key={w}>
          {w} It is ignored, and agents get no secrets from this copy.
        </Warning>
      ))}
      {v.missing_apps.map((w) => (
        <Warning key={w}>{w}</Warning>
      ))}
      {v.agent_policy && v.differs.length > 0 && (
        <Warning>
          This checkout's <Mono>[secrets]</Mono> in <Mono>gittem.toml</Mono>{" "}
          differs from the policy agents use, in {v.differs.join(", ")}. This
          page shows what agents get under theirs: {policyLabel(v.agent_policy)}
          . They use this copy once it is merged
          {v.policy_warnings.length === 0 && (
            <>
              , or trusted with <Mono>gm secrets trust</Mono>
            </>
          )}
          .
        </Warning>
      )}
      {syncError && (
        <div className="flex items-start gap-2 rounded-lg border border-destructive/40 bg-destructive/5 px-3 py-2 text-sm">
          <AlertTriangleIcon className="mt-0.5 size-4 shrink-0 text-destructive" />
          <span className="break-words">{syncError}</span>
        </div>
      )}

      <section className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <div role="tablist" className="flex gap-1 rounded-lg bg-muted p-1">
            {v.stages.map((s) => (
              <Pressable
                key={s.stage}
                role="tab"
                aria-selected={s.stage === cur?.stage}
                onClick={() => setStage(s.stage)}
                className={cn(
                  "rounded-md px-3 py-1 text-sm capitalize transition-colors",
                  s.stage === cur?.stage
                    ? "bg-background text-foreground shadow-sm"
                    : "text-muted-foreground hover:text-foreground"
                )}
              >
                {s.stage}
                {s.synced_at ? (
                  <span className="ml-1.5 text-xs text-muted-foreground tabular-nums">
                    {s.names.length}
                  </span>
                ) : null}
              </Pressable>
            ))}
          </div>
          <div className="flex-1" />
          <Button size="sm" variant="outline" onClick={sync} disabled={syncing}>
            {syncing ? (
              <Loader2Icon className="size-4 animate-spin" />
            ) : (
              <RefreshCwIcon className="size-4" />
            )}
            {syncing ? "Syncing…" : `Sync ${cur?.stage ?? ""}`}
          </Button>
        </div>
        {cur && <NamesTable stage={cur} />}
      </section>

      {v.agents && (
        <section className="flex flex-col gap-2">
          <h2 className="text-sm font-medium">Agent rules</h2>
          <div className="grid gap-2 text-sm sm:grid-cols-3">
            <Rule label="Stages">{v.agents.stages.join(", ")}</Rule>
            <Rule label="Withheld">
              {v.agents.deny.length
                ? v.agents.deny.map((d) => <Mono key={d}>{d} </Mono>)
                : "None"}
            </Rule>
            <Rule label="Commands">
              {v.agents.commands.length
                ? v.agents.commands.map((c) => <Mono key={c}>{c} </Mono>)
                : "Any"}
            </Rule>
            {v.agents.proxy.length > 0 && (
              <Rule label="Protected: only sent to">
                {v.agents.proxy.map((r) => (
                  <div key={r.name + r.hosts.join()}>
                    <Mono>{r.name}</Mono> → {r.hosts.join(", ")}
                  </div>
                ))}
              </Rule>
            )}
            {v.agents.approve.length > 0 && (
              <Rule label="A person approves">
                {v.agents.approve.map((r) => (
                  <div key={r.name}>
                    <Mono>{r.name}</Mono>{" "}
                    {r.every === "run" ? "every run" : "once per session"}
                  </div>
                ))}
              </Rule>
            )}
            {v.agents.databases.length > 0 && (
              <Rule label="Protected: gm logs in to the database">
                {v.agents.databases.map((r) => {
                  const name = "url" in r ? r.url : r.password
                  return (
                    <div key={name}>
                      <Mono>{name}</Mono>
                    </div>
                  )
                })}
              </Rule>
            )}
          </div>
        </section>
      )}

      <Approved />

      <Activity events={v.audit} />
    </div>
  )
}

/** Approvals in force in this project, to end one early. */
function Approved() {
  const project = useHub(currentProjectId)
  const active = useSecretRequests().filter(
    (r) => !r.waiting && r.project === project
  )
  if (active.length === 0) return null
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-sm font-medium">Approved for running sessions</h2>
      <div className="divide-y rounded-lg border text-sm">
        {active.map((r) => (
          <div key={r.id} className="flex items-center gap-3 px-3 py-2">
            <Badge variant="secondary">{r.who}</Badge>
            <span className="min-w-0 flex-1 break-words">
              <Mono>{r.names.join(", ")}</Mono>{" "}
              <span className="text-muted-foreground">
                {r.stage}, asked {timeAgo(r.at)}
              </span>
            </span>
            <Button
              size="sm"
              variant="outline"
              onClick={() => answerRequest(r, false)}
            >
              Revoke
            </Button>
          </div>
        ))}
      </div>
    </section>
  )
}

function Rule({
  label,
  children,
}: {
  label: string
  children: React.ReactNode
}) {
  return (
    <div className="rounded-lg border px-3 py-2">
      <div className="text-xs text-muted-foreground">{label}</div>
      <div className="mt-0.5 break-words">{children}</div>
    </div>
  )
}

function NamesTable({ stage }: { stage: SecretStage }) {
  const [filter, setFilter] = useState("")
  const rows = useMemo(() => {
    const f = filter.trim().toLowerCase()
    return f
      ? stage.names.filter(
          (n) =>
            n.name.toLowerCase().includes(f) || n.from.toLowerCase().includes(f)
        )
      : stage.names
  }, [stage, filter])

  if (!stage.synced_at && stage.names.length === 0) {
    return (
      <EmptyState
        icon={KeyRoundIcon}
        title={`No ${stage.stage} secrets on this machine`}
      >
        Sync them here, or run{" "}
        <Mono>gm secrets sync --stage {stage.stage}</Mono>.
      </EmptyState>
    )
  }
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <Input
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder="Filter names"
          className="h-8 max-w-xs"
        />
        <span className="text-xs text-muted-foreground tabular-nums">
          {num(rows.length)} of {num(stage.names.length)}
        </span>
        {stage.failed.length > 0 && (
          <Badge variant="outline" className="border-warning/50 text-warning">
            {stage.failed.length} couldn't be read
          </Badge>
        )}
      </div>
      <div className="max-h-[480px] overflow-auto rounded-lg border">
        <Table>
          <TableHeader className="sticky top-0 bg-background">
            <TableRow>
              <TableHead>Name</TableHead>
              <TableHead>Kind</TableHead>
              <TableHead>Source</TableHead>
              <TableHead className="text-right">Agents</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((n) => (
              <TableRow key={n.name}>
                <TableCell>
                  <Mono>{n.name}</Mono>
                </TableCell>
                <TableCell className="text-muted-foreground">
                  {KIND_LABEL[n.kind] ?? n.kind}
                </TableCell>
                <TableCell className="max-w-[320px] truncate text-muted-foreground">
                  <Mono>{n.from}</Mono>
                </TableCell>
                <TableCell className="text-right">
                  {n.agents && n.approval && (
                    <Badge
                      variant="outline"
                      className="mr-1"
                      title={
                        n.approval === "run"
                          ? "Agents ask a person for every run"
                          : "Agents ask a person once per session"
                      }
                    >
                      Asks first
                    </Badge>
                  )}
                  {n.agents && (n.database || n.proxy.length > 0) ? (
                    <Badge
                      variant="secondary"
                      title={
                        n.database
                          ? "Agents' commands get a placeholder; gm logs in to the database for them"
                          : `Agents' commands get a placeholder; gm sends the value only to ${n.proxy.join(", ")}`
                      }
                    >
                      Protected
                    </Badge>
                  ) : n.agents ? (
                    <span className="text-muted-foreground">Can use</span>
                  ) : (
                    <Badge variant="outline">Withheld</Badge>
                  )}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
    </div>
  )
}

function Activity({ events }: { events: SecretEvent[] }) {
  const [all, setAll] = useState(false)
  const shown = all ? events : events.slice(0, 15)
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-sm font-medium">Activity</h2>
      {events.length === 0 ? (
        <p className="text-sm text-muted-foreground">Nothing yet.</p>
      ) : (
        <div className="rounded-lg border">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-28">When</TableHead>
                <TableHead>Who</TableHead>
                <TableHead>What</TableHead>
                <TableHead>Stage</TableHead>
                <TableHead className="text-right">Names</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {shown.map((e, i) => (
                <TableRow key={`${e.at}-${i}`}>
                  <TableCell className="text-muted-foreground tabular-nums">
                    {timeAgo(e.at)}
                  </TableCell>
                  <TableCell>
                    {e.who.startsWith("agent:") ? (
                      <Badge variant="secondary">{e.who.slice(6)}</Badge>
                    ) : (
                      "You"
                    )}
                  </TableCell>
                  <TableCell className="max-w-[420px]">
                    <div className="flex items-center gap-2">
                      {!e.allowed && (
                        <Badge variant="destructive">Denied</Badge>
                      )}
                      <span className="truncate">
                        <span className="text-muted-foreground">
                          {e.action}
                        </span>{" "}
                        <Mono>{e.detail}</Mono>
                      </span>
                    </div>
                  </TableCell>
                  <TableCell className="text-muted-foreground capitalize">
                    {e.stage || "—"}
                  </TableCell>
                  <TableCell className="text-right tabular-nums">
                    {e.names || "—"}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      )}
      {events.length > 15 && (
        <Button
          variant="ghost"
          size="sm"
          className="self-start"
          onClick={() => setAll(!all)}
        >
          {all ? "Show fewer" : `Show all ${events.length}`}
        </Button>
      )}
    </section>
  )
}
