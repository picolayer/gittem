import { useState } from "react"
import { Link } from "react-router"
import {
  AlertTriangleIcon,
  ArrowRightIcon,
  BotIcon,
  CheckCircle2Icon,
  FileJson2Icon,
  ImportIcon,
  OctagonAlertIcon,
  PlayIcon,
  RefreshCwIcon,
  XCircleIcon,
} from "lucide-react"

import { Pill, Segmented } from "@/components/app/mock-ui"
import {
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  soon,
  SoonButton,
} from "@/components/app/preview"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { cn } from "@/lib/utils"
import {
  API_COLLECTION,
  API_ENVS,
  API_EXCHANGE,
  CONTRACTS,
  MIGRATION_LINT,
  type ApiEnv,
  type Contract,
  type SyncStatus,
} from "@/mock/contracts"

const SYNC_CLS: Record<SyncStatus, string> = {
  "in sync": "text-success",
  drifted: "text-warning",
  regenerate: "text-muted-foreground",
}

function SyncBadge({ status }: { status: SyncStatus }) {
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1.5 text-[11px] font-medium whitespace-nowrap",
        SYNC_CLS[status]
      )}
    >
      <span className="size-1.5 rounded-full bg-current" />
      {status}
    </span>
  )
}

function ChangeBadge({
  level,
}: {
  level: NonNullable<Contract["change"]>["level"]
}) {
  const cls = {
    compatible: "border-success/30 bg-success/10 text-success",
    breaking: "border-destructive/30 bg-destructive/10 text-destructive",
    dangerous: "border-warning/30 bg-warning/10 text-warning",
  }[level]
  return (
    <span
      className={cn(
        "inline-flex h-5 items-center rounded-full border px-2 text-[11px] font-medium",
        cls
      )}
    >
      {level}
    </span>
  )
}

function ContractCard({ c }: { c: Contract }) {
  return (
    <Card size="sm">
      <CardContent className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <Mono className="font-medium">{c.name}</Mono>
          <Pill>{c.kind}</Pill>
          <span className="ml-auto font-mono text-[11px] text-muted-foreground">
            {c.version}
          </span>
        </div>
        <div className="grid gap-3 md:grid-cols-[minmax(0,1fr)_auto_minmax(0,1.4fr)] md:items-center">
          <div className="rounded-lg border bg-muted/30 px-3 py-2">
            <div className="text-[11px] text-muted-foreground">
              Source of truth · {c.repo}
            </div>
            <div className="truncate font-mono text-xs" title={c.source}>
              {c.source}
            </div>
            <div className="mt-0.5 text-[11px] text-muted-foreground">
              {c.tool}
            </div>
          </div>
          <ArrowRightIcon className="hidden size-4 text-muted-foreground md:block" />
          <div className="flex flex-col divide-y rounded-lg border">
            {c.consumers.map((k) => (
              <div
                key={k.target}
                className="flex items-center gap-2 px-3 py-1.5 text-xs"
              >
                <span className="w-12 shrink-0 font-medium">{k.lang}</span>
                <Mono className="min-w-0 flex-1 truncate text-muted-foreground">
                  {k.target}
                </Mono>
                <span className="hidden text-[11px] text-muted-foreground lg:inline">
                  {k.repo}
                </span>
                <SyncBadge status={k.status} />
              </div>
            ))}
          </div>
        </div>
        {c.change && (
          <div
            className={cn(
              "flex flex-wrap items-center gap-2 rounded-lg border px-3 py-2 text-xs",
              c.change.level === "breaking" &&
                "border-destructive/30 bg-destructive/[0.05]",
              c.change.level === "dangerous" &&
                "border-warning/30 bg-warning/[0.06]"
            )}
          >
            <ChangeBadge level={c.change.level} />
            <span className="min-w-0 flex-1">{c.change.text}</span>
            {c.change.intent && (
              <Link
                to={`/intents/${c.change.intent}`}
                className="font-mono text-muted-foreground hover:text-foreground"
              >
                {c.change.intent}
              </Link>
            )}
          </div>
        )}
      </CardContent>
    </Card>
  )
}

const METHOD_CLS: Record<string, string> = {
  GET: "text-muted-foreground",
  POST: "text-foreground",
  PATCH: "text-foreground",
  DELETE: "text-destructive",
}

function statusCls(s: number) {
  if (s >= 500) return "text-destructive"
  if (s >= 400) return "text-warning"
  return "text-success"
}

function ApiTesting() {
  const [env, setEnv] = useState<ApiEnv>("preview-INT-148")
  const [sel, setSel] = useState("refund")
  const req =
    API_COLLECTION.requests.find((r) => r.id === sel) ??
    API_COLLECTION.requests[0]
  const failing = API_COLLECTION.requests.filter(
    (r) => r.asserts.passed < r.asserts.total
  ).length

  return (
    <div className="flex flex-col gap-3">
      <SectionTitle
        right={
          <div className="flex flex-wrap items-center gap-2">
            <SoonButton
              size="sm"
              feature="Importing Postman, Insomnia and Bruno collections"
            >
              <ImportIcon /> Import from Postman
            </SoonButton>
            <SoonButton
              size="sm"
              variant="default"
              feature="Running API collections"
              stage={1}
            >
              <PlayIcon /> Run collection
            </SoonButton>
          </div>
        }
      >
        API testing
      </SectionTitle>
      <div className="flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
        <span className="flex items-center gap-1.5">
          <FileJson2Icon className="size-3.5" />
          <Mono className="text-foreground">
            .gittem/api/{API_COLLECTION.name}
          </Mono>{" "}
          · {API_COLLECTION.from}
        </span>
        <Segmented
          value={env}
          options={API_ENVS}
          onChange={setEnv}
          className="ml-auto"
        />
      </div>
      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_minmax(0,1.15fr)]">
        <Card className="gap-0 self-start py-0">
          {API_COLLECTION.requests.map((r) => {
            const ok = r.asserts.passed === r.asserts.total
            return (
              <button
                key={r.id}
                onClick={() => setSel(r.id)}
                className={cn(
                  "flex items-center gap-3 border-b px-4 py-2.5 text-left transition-colors last:border-0 hover:bg-muted/40",
                  sel === r.id && "bg-muted hover:bg-muted"
                )}
              >
                <span
                  className={cn(
                    "w-12 shrink-0 font-mono text-[11px] font-semibold",
                    METHOD_CLS[r.method]
                  )}
                >
                  {r.method}
                </span>
                <div className="min-w-0 flex-1">
                  <div className="truncate text-[13px] font-medium">
                    {r.name}
                  </div>
                  <Mono className="block truncate text-[11px] text-muted-foreground">
                    {r.path}
                  </Mono>
                </div>
                <span
                  className={cn(
                    "font-mono text-xs tabular-nums",
                    statusCls(r.status)
                  )}
                >
                  {r.status}
                </span>
                <span className="w-14 text-right font-mono text-xs text-muted-foreground tabular-nums">
                  {r.ms}ms
                </span>
                {ok ? (
                  <CheckCircle2Icon className="size-4 text-success" />
                ) : (
                  <XCircleIcon className="size-4 text-destructive" />
                )}
              </button>
            )
          })}
          <div className="flex items-center justify-between border-t px-4 py-2 text-[11px] text-muted-foreground">
            <span>
              last run on <Mono className="text-foreground">{env}</Mono> · 4m
              ago
            </span>
            <span className={failing ? "text-destructive" : "text-success"}>
              {failing ? `${failing} failing` : "all passing"}
            </span>
          </div>
        </Card>

        <Card className="gap-0 overflow-hidden py-0">
          <div className="flex items-center gap-2 border-b px-4 py-2.5 text-sm">
            <span
              className={cn(
                "font-mono text-xs font-semibold",
                METHOD_CLS[req.method]
              )}
            >
              {req.method}
            </span>
            <Mono className="truncate text-xs">{req.path}</Mono>
            <span
              className={cn("ml-auto font-mono text-xs", statusCls(req.status))}
            >
              {req.status}
            </span>
            <span className="font-mono text-xs text-muted-foreground">
              {req.ms}ms
            </span>
          </div>
          <div className="grid md:grid-cols-2 md:divide-x">
            <div className="min-w-0">
              <div className="px-4 pt-2.5 text-[11px] font-medium text-muted-foreground">
                Request
              </div>
              <pre className="gm-scroll overflow-auto px-4 py-2 font-mono text-[11.5px] leading-relaxed">
                {API_EXCHANGE.request}
              </pre>
            </div>
            <div className="min-w-0 border-t md:border-t-0">
              <div className="px-4 pt-2.5 text-[11px] font-medium text-muted-foreground">
                Response
              </div>
              <pre className="gm-scroll overflow-auto px-4 py-2 font-mono text-[11.5px] leading-relaxed">
                {API_EXCHANGE.response}
              </pre>
            </div>
          </div>
          <div className="flex flex-col gap-1 border-t px-4 py-2.5">
            {API_EXCHANGE.asserts.map((a) => (
              <div key={a.text} className="flex items-center gap-2 text-xs">
                {a.ok ? (
                  <CheckCircle2Icon className="size-3.5 text-success" />
                ) : (
                  <XCircleIcon className="size-3.5 text-destructive" />
                )}
                <span>{a.text}</span>
              </div>
            ))}
            <div className="text-[11px] text-muted-foreground">
              {req.id === "refund"
                ? "Showing the recorded exchange for this request."
                : "Sample exchange shown for the partial refund request."}{" "}
              Secrets are injected per environment, never stored in the
              collection.
            </div>
          </div>
        </Card>
      </div>
      <div className="flex items-start gap-2.5 rounded-xl border px-4 py-3 text-[13px] text-muted-foreground">
        <BotIcon className="mt-0.5 size-4 shrink-0" />
        <div>
          Agents run the same collections through MCP (
          <Mono className="text-foreground">api.run</Mono>,{" "}
          <Mono className="text-foreground">api.request</Mono>) to check their
          own work against a running service, and{" "}
          <Mono className="text-foreground">gm api run</Mono> does it from the
          terminal. In CI they run as contract tests against the schema and
          recorded snapshots.
        </div>
      </div>
    </div>
  )
}

export function ContractsPage() {
  const consumers = CONTRACTS.flatMap((c) => c.consumers)
  const drifted = consumers.filter((k) => k.status !== "in sync").length
  const breaking = CONTRACTS.filter(
    (c) => c.change && c.change.level !== "compatible"
  ).length

  return (
    <Page>
      <PageHeader
        icon={FileJson2Icon}
        title="Contracts & APIs"
        badge={<PreviewBadge />}
        description="Database schemas, OpenAPI, protobuf and Zod as first-class code: one source of truth, generated consumers in every language, breaking changes caught before merge, and API tests that live in the repo."
        actions={
          <>
            <SoonButton feature="Declaring contracts in .gittem/contracts.yaml">
              Add contract
            </SoonButton>
            <SoonButton
              feature="Regenerating contract consumers"
              variant="default"
              stage={1}
            >
              <RefreshCwIcon /> Regenerate {drifted} consumers
            </SoonButton>
          </>
        }
      />
      <PreviewBanner>
        Contracts and consumers are declared in{" "}
        <Mono>.gittem/contracts.yaml</Mono>; generation runs as cached jobs and
        drift is checked on every change.
      </PreviewBanner>

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Contracts"
          value={CONTRACTS.length}
          hint="Postgres · OpenAPI · protobuf · Zod"
        />
        <Stat
          label="Consumers"
          value={consumers.length}
          hint="TS · Python · Go · Rust in 5 repos"
        />
        <Stat
          label="Out of sync"
          icon={RefreshCwIcon}
          tone="warning"
          value={drifted}
          hint="drifted or needs regenerate"
        />
        <Stat
          label="Breaking / dangerous"
          icon={OctagonAlertIcon}
          tone="destructive"
          value={breaking}
          hint="blocking merge until resolved"
        />
      </div>

      <SectionTitle>Contracts</SectionTitle>
      <div className="grid gap-3 2xl:grid-cols-2">
        {CONTRACTS.map((c) => (
          <ContractCard key={c.id} c={c} />
        ))}
      </div>

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <AlertTriangleIcon className="size-4 text-muted-foreground" />{" "}
            Migration lint
          </CardTitle>
          <CardDescription>
            Lock and data-loss risks, reversibility and ordering against
            deploys, checked before merge and tested on a Neon branch.
          </CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col divide-y">
          {MIGRATION_LINT.map((m, i) => (
            <div
              key={i}
              className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2 text-sm"
            >
              {m.level === "pass" ? (
                <CheckCircle2Icon className="size-4 shrink-0 text-success" />
              ) : m.level === "warn" ? (
                <AlertTriangleIcon className="size-4 shrink-0 text-warning" />
              ) : (
                <XCircleIcon className="size-4 shrink-0 text-destructive" />
              )}
              <Mono className="w-52 shrink-0 truncate text-xs">{m.file}</Mono>
              <Pill>{m.check}</Pill>
              <span className="min-w-0 flex-1 text-xs text-muted-foreground">
                {m.detail}
              </span>
              {m.level !== "pass" && (
                <button
                  onClick={() => soon("Expand/contract migration guidance")}
                  className="text-xs text-muted-foreground hover:text-foreground"
                >
                  Fix with agent
                </button>
              )}
            </div>
          ))}
        </CardContent>
      </Card>

      <ApiTesting />
    </Page>
  )
}
