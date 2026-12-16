import { useState } from "react"
import {
  ArrowDownToLineIcon,
  ArrowLeftRightIcon,
  ArrowUpFromLineIcon,
  BotIcon,
  CheckCircle2Icon,
  EyeOffIcon,
  KeyRoundIcon,
  PlusIcon,
  RefreshCwIcon,
  RotateCwIcon,
  ScrollTextIcon,
  ShieldCheckIcon,
  TriangleAlertIcon,
  XCircleIcon,
} from "lucide-react"

import { Avatar, Pill } from "@/components/app/mock-ui"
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
import { StatusDot } from "@/components/app/status"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { cn } from "@/lib/utils"
import {
  DRIFT_WARNINGS,
  ENV_NAMES,
  ENV_VARS,
  SECRET_AUDIT,
  SECRET_SYNCS,
  type EnvName,
  type SecretSync,
} from "@/mock/secrets"

const MASK = "••••••••"

const DIRECTION_ICON: Record<
  SecretSync["direction"],
  typeof ArrowLeftRightIcon
> = {
  pull: ArrowDownToLineIcon,
  push: ArrowUpFromLineIcon,
  "two-way": ArrowLeftRightIcon,
}

export function SecretsPage() {
  const [env, setEnv] = useState<EnvName | "all">("all")
  const vars =
    env === "all" ? ENV_VARS : ENV_VARS.filter((v) => v.envs[env] !== undefined)
  const secrets = ENV_VARS.filter((v) => v.secret).length
  const dueRotation = ENV_VARS.filter((v) => v.rotateDue).length

  return (
    <Page>
      <PageHeader
        icon={KeyRoundIcon}
        title="Secrets & Env"
        badge={<PreviewBadge />}
        description="One place for environment variables and secrets across dev, preview, staging and prod. Synced with the systems you already use, injected into nodes, jobs and environments, and brokered for agents so they never see values."
        actions={
          <>
            <SoonButton feature="Secret sync" stage={1}>
              <RefreshCwIcon /> Sync now
            </SoonButton>
            <SoonButton
              feature="Adding variables and secrets"
              variant="default"
              stage={1}
            >
              <PlusIcon /> Add variable
            </SoonButton>
          </>
        }
      />
      <PreviewBanner stage={1}>
        Same variables on your laptop, your nodes and in CI:{" "}
        <Mono>gm env pull</Mono> replaces copying <Mono>.env</Mono> files
        around. Values shown here are always masked.
      </PreviewBanner>

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Variables"
          icon={KeyRoundIcon}
          tone="primary"
          value={ENV_VARS.length}
          hint={`${secrets} secrets · ${ENV_VARS.length - secrets} config`}
        />
        <Stat
          label="Synced systems"
          icon={ArrowLeftRightIcon}
          tone="success"
          value={SECRET_SYNCS.length}
          hint={`${SECRET_SYNCS.filter((s) => s.status === "in sync").length} in sync`}
        />
        <Stat
          label="Drift"
          icon={TriangleAlertIcon}
          tone="warning"
          value={DRIFT_WARNINGS.length}
          hint="needs a decision"
        />
        <Stat
          label="Rotation due"
          icon={RotateCwIcon}
          tone="warning"
          value={dueRotation}
          hint="within 7 days"
        />
      </div>

      {DRIFT_WARNINGS.length > 0 && (
        <div className="flex flex-col gap-2">
          {DRIFT_WARNINGS.map((d) => (
            <div
              key={d.key}
              className="flex flex-wrap items-center gap-3 rounded-xl border border-warning/30 bg-warning/[0.06] px-4 py-2.5 text-sm"
            >
              <TriangleAlertIcon className="size-4 shrink-0 text-warning" />
              <Mono className="font-medium">{d.key}</Mono>
              <Pill>{d.env}</Pill>
              <span className="min-w-0 flex-1 text-muted-foreground">
                {d.detail}
              </span>
              <SoonButton size="sm" feature="Resolving secret drift" stage={1}>
                Resolve
              </SoonButton>
            </div>
          ))}
        </div>
      )}

      <SectionTitle
        right={
          <div className="flex rounded-lg border bg-muted/40 p-0.5 text-xs">
            {(["all", ...ENV_NAMES] as const).map((e) => (
              <button
                key={e}
                onClick={() => setEnv(e)}
                className={cn(
                  "rounded-md px-2.5 py-1 font-medium text-muted-foreground transition-colors",
                  env === e && "bg-card text-foreground shadow-xs"
                )}
              >
                {e}
              </button>
            ))}
          </div>
        }
      >
        Variables
      </SectionTitle>
      <Card className="py-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="pl-4">Key</TableHead>
              {ENV_NAMES.map((e) => (
                <TableHead
                  key={e}
                  className={cn(env !== "all" && env !== e && "opacity-40")}
                >
                  {e}
                </TableHead>
              ))}
              <TableHead>Source</TableHead>
              <TableHead>Who may use it</TableHead>
              <TableHead className="pr-4 text-right">Rotation</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {vars.map((v) => (
              <TableRow key={v.key}>
                <TableCell className="pl-4">
                  <div className="flex items-center gap-2">
                    {v.secret ? (
                      <EyeOffIcon className="size-3.5 text-muted-foreground" />
                    ) : (
                      <span className="size-3.5" />
                    )}
                    <Mono className="text-xs font-medium">{v.key}</Mono>
                    {v.drift && (
                      <TriangleAlertIcon className="size-3.5 text-warning" />
                    )}
                  </div>
                </TableCell>
                {ENV_NAMES.map((e) => {
                  const val = v.envs[e]
                  return (
                    <TableCell
                      key={e}
                      className={cn(
                        "font-mono text-xs",
                        env !== "all" && env !== e && "opacity-40"
                      )}
                    >
                      {val === undefined ? (
                        <span className="text-muted-foreground/50">—</span>
                      ) : v.secret ? (
                        <button
                          onClick={() =>
                            soon("Revealing secrets (humans only, audited)", 1)
                          }
                          className="tracking-widest text-muted-foreground hover:text-foreground"
                          title="Masked. Reveal is audited and humans only."
                        >
                          {MASK}
                        </button>
                      ) : (
                        <span>{val}</span>
                      )}
                    </TableCell>
                  )
                })}
                <TableCell className="text-xs text-muted-foreground">
                  {v.source}
                </TableCell>
                <TableCell>
                  <div className="flex flex-wrap gap-1">
                    {v.access.map((a) => (
                      <Pill
                        key={a}
                        className={cn(
                          a.includes("brokered") &&
                            "border-primary/30 text-primary"
                        )}
                      >
                        {a.includes("brokered") && (
                          <BotIcon className="mr-1 size-3" />
                        )}
                        {a}
                      </Pill>
                    ))}
                  </div>
                </TableCell>
                <TableCell className="pr-4 text-right text-xs">
                  {v.rotateDue ? (
                    <span className="font-medium text-warning">
                      {v.rotateDue}
                    </span>
                  ) : (
                    <span className="text-muted-foreground">
                      {v.rotated ?? "—"}
                    </span>
                  )}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </Card>

      <div className="grid gap-6 lg:grid-cols-[1fr_380px]">
        <div className="flex flex-col gap-3">
          <SectionTitle>External systems</SectionTitle>
          <div className="grid gap-3 md:grid-cols-2">
            {SECRET_SYNCS.map((s) => {
              const Dir = DIRECTION_ICON[s.direction]
              return (
                <Card key={s.system} size="sm">
                  <CardContent className="flex items-center gap-3">
                    <div
                      className="flex size-10 shrink-0 items-center justify-center rounded-xl border bg-muted/60 font-mono text-sm font-semibold"
                      style={{
                        color: `color-mix(in oklch, ${s.color} 35%, var(--foreground))`,
                      }}
                    >
                      {s.mono}
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span className="truncate font-medium">{s.system}</span>
                        <StatusDot
                          tone={
                            s.status === "in sync"
                              ? "success"
                              : s.status === "drift"
                                ? "warning"
                                : "destructive"
                          }
                        />
                      </div>
                      <div className="truncate text-xs text-muted-foreground">
                        {s.envs} · {s.keys} keys
                      </div>
                    </div>
                    <div className="text-right text-[11px] text-muted-foreground">
                      <div className="flex items-center justify-end gap-1 font-medium text-foreground">
                        <Dir className="size-3.5" /> {s.direction}
                      </div>
                      <div
                        className={cn(
                          s.status === "error" && "text-destructive",
                          s.status === "drift" && "text-warning"
                        )}
                      >
                        {s.status === "in sync"
                          ? s.lastSync
                          : `${s.status} · ${s.lastSync}`}
                      </div>
                    </div>
                  </CardContent>
                </Card>
              )
            })}
          </div>
        </div>

        <div className="flex flex-col gap-3">
          <SectionTitle>Access model</SectionTitle>
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <ShieldCheckIcon className="size-4 text-primary" /> Brokered
                access
              </CardTitle>
              <CardDescription>
                Agents ask the broker to run a job or call an API with a secret.
                The value is injected into the process and never enters the
                agent's context, logs or memory.
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-1.5 text-sm">
              {[
                "Prod secrets need a human approval per use",
                "Scoped to node labels: owned, cloud, bench",
                "Dynamic DB creds leased per job, revoked after",
                "Every read is written to the audit log",
              ].map((t) => (
                <div key={t} className="flex items-start gap-2">
                  <CheckCircle2Icon className="mt-0.5 size-3.5 shrink-0 text-success" />
                  <span className="text-muted-foreground">{t}</span>
                </div>
              ))}
              <SoonButton
                size="sm"
                className="mt-2"
                feature="Secret access policies"
                stage={1}
              >
                Edit access policy
              </SoonButton>
            </CardContent>
          </Card>
        </div>
      </div>

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <ScrollTextIcon className="size-4 text-primary" /> Audit log
          </CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col divide-y">
          {SECRET_AUDIT.map((a) => (
            <div
              key={a.at + a.what}
              className="flex items-center gap-2.5 py-2 text-sm"
            >
              {a.ok ? (
                <CheckCircle2Icon className="size-4 shrink-0 text-success" />
              ) : (
                <XCircleIcon className="size-4 shrink-0 text-destructive" />
              )}
              <Avatar
                name={a.who}
                agent={a.kind !== "human"}
                className="size-5 text-[9px]"
              />
              <span className="min-w-0 flex-1">
                <Mono className="text-xs">{a.who}</Mono>{" "}
                <span className="text-muted-foreground">{a.what}</span>
              </span>
              <span className="w-14 text-right font-mono text-xs text-muted-foreground">
                {a.at}
              </span>
            </div>
          ))}
        </CardContent>
      </Card>
    </Page>
  )
}
