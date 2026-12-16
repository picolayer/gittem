import { useState } from "react"
import { Link } from "react-router"
import {
  BotIcon,
  BoxIcon,
  CircleCheckIcon,
  CpuIcon,
  FileBadgeIcon,
  PackageIcon,
  PauseCircleIcon,
  PlayIcon,
  ShieldCheckIcon,
  SmartphoneIcon,
  Undo2Icon,
  type LucideIcon,
} from "lucide-react"

import { CheckIcon, Pill, Segmented } from "@/components/app/mock-ui"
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
import { Button } from "@/components/ui/button"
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
  DEPLOY_TARGETS,
  DEVICES,
  RELEASES,
  ROLLOUT,
  ROLLOUT_EVENTS,
  type ArtifactKind,
  type DeviceStatus,
  type Release,
} from "@/mock/releases"

const KIND_ICON: Record<ArtifactKind, LucideIcon> = {
  firmware: CpuIcon,
  container: BoxIcon,
  binary: PackageIcon,
  model: BotIcon,
  app: SmartphoneIcon,
}

const STATUS_CLS: Record<Release["status"], string> = {
  "rolling out": "border-warning/30 bg-warning/10 text-warning",
  released: "border-success/30 bg-success/10 text-success",
  draft: "",
  "rolled back": "border-destructive/30 bg-destructive/10 text-destructive",
}

const DEVICE_CLS: Record<DeviceStatus, string> = {
  downloading: "text-foreground",
  installing: "text-foreground",
  verifying: "text-foreground",
  healthy: "text-success",
  "rolled back": "text-destructive",
  waiting: "text-muted-foreground",
}

function Releases() {
  const [sel, setSel] = useState(RELEASES[0].version)
  const r = RELEASES.find((x) => x.version === sel) ?? RELEASES[0]
  return (
    <div className="grid gap-6 xl:grid-cols-[1fr_420px]">
      <Card className="gap-0 py-0">
        {RELEASES.map((x) => {
          const Icon = KIND_ICON[x.kind]
          return (
            <button
              key={x.version}
              type="button"
              onClick={() => setSel(x.version)}
              className={cn(
                "grid items-center gap-x-3 gap-y-0.5 border-b px-4 py-2.5 text-left transition-colors last:border-0 hover:bg-muted/40 md:grid-cols-[20px_minmax(0,1fr)_minmax(0,1.2fr)_auto]",
                x.version === sel && "bg-muted/60"
              )}
            >
              <Icon className="size-4 text-muted-foreground" />
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-medium">{x.name}</span>
                  <Mono className="text-xs">{x.version}</Mono>
                </div>
                <div className="text-[11px] text-muted-foreground">
                  {x.kind} · {x.size}
                </div>
              </div>
              <div className="truncate text-xs text-muted-foreground">
                {x.targets.join(", ")}
              </div>
              <Pill className={STATUS_CLS[x.status]}>{x.status}</Pill>
            </button>
          )
        })}
      </Card>
      <Card size="sm">
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            {r.name} <Mono>{r.version}</Mono>
          </CardTitle>
          <CardDescription>{r.built}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-3 text-xs">
          <div className="grid grid-cols-[80px_1fr] gap-x-3 gap-y-1.5">
            <span className="text-muted-foreground">Artifact</span>
            <Mono className="truncate">{r.artifact}</Mono>
            <span className="text-muted-foreground">Digest</span>
            <Mono>{r.digest}</Mono>
            <span className="text-muted-foreground">Signature</span>
            <span className="flex items-center gap-1.5">
              <ShieldCheckIcon className="size-3.5 text-success" />
              {r.signed}
            </span>
            <span className="text-muted-foreground">SBOM</span>
            <span className="flex items-center gap-1.5">
              <FileBadgeIcon className="size-3.5 text-muted-foreground" />
              {r.sbom}
            </span>
          </div>
          <div className="border-t pt-2.5">
            <div className="mb-1.5 font-medium">Changelog from intents</div>
            {r.changelog.map((c) => (
              <Link
                key={c.intent}
                to={`/intents/${c.intent}`}
                className="flex items-center gap-2 rounded-md px-1 py-0.5 hover:bg-muted/60"
              >
                <Mono className="w-14 shrink-0 text-muted-foreground">
                  {c.intent}
                </Mono>
                <span className="truncate">{c.title}</span>
              </Link>
            ))}
          </div>
          <div className="flex flex-wrap gap-2 border-t pt-2.5">
            <SoonButton size="sm" feature="Deploying a release to a target">
              Deploy to…
            </SoonButton>
            <SoonButton size="sm" variant="ghost" feature="Release notes">
              Release notes
            </SoonButton>
          </div>
        </CardContent>
      </Card>
    </div>
  )
}

function Waves() {
  return (
    <div className="grid gap-3 md:grid-cols-3">
      {ROLLOUT.waves.map((w) => {
        const pct = (w.done / w.devices) * 100
        const failPct = (w.failed / w.devices) * 100
        return (
          <div
            key={w.name}
            className={cn(
              "flex flex-col gap-2 rounded-xl border p-3",
              w.state === "paused" && "border-warning/40 bg-warning/[0.04]"
            )}
          >
            <div className="flex items-center justify-between gap-2 text-sm">
              <span className="font-medium">{w.name}</span>
              <Mono className="text-xs text-muted-foreground">{w.pct}%</Mono>
            </div>
            <div className="relative h-1.5 overflow-hidden rounded-full bg-muted">
              <div
                className="absolute inset-y-0 left-0 rounded-full bg-foreground/75"
                style={{ width: `${pct}%` }}
              />
              {w.failed > 0 && (
                <div
                  className="absolute inset-y-0 rounded-full bg-destructive"
                  style={{
                    left: `${pct}%`,
                    width: `${Math.max(failPct, 1.5)}%`,
                  }}
                />
              )}
            </div>
            <div className="flex items-center justify-between text-[11px] text-muted-foreground">
              <span className="font-mono tabular-nums">
                {w.done}/{w.devices} robots
                {w.failed > 0 && (
                  <span className="text-destructive">
                    {" "}
                    · {w.failed} rolled back
                  </span>
                )}
              </span>
              <span
                className={cn(
                  w.state === "done" && "text-success",
                  w.state === "paused" && "text-warning"
                )}
              >
                {w.state}
              </span>
            </div>
          </div>
        )
      })}
    </div>
  )
}

function FleetMap() {
  const models = ["AMR-200", "AMR-300", "Picker-X"] as const
  return (
    <div className="overflow-hidden rounded-lg border text-xs">
      <div className="grid grid-cols-[1.4fr_repeat(3,1fr)] border-b bg-muted/40 px-3 py-1.5 text-[11px] text-muted-foreground">
        <span>Site</span>
        {models.map((m) => (
          <span key={m} className="text-right font-mono">
            {m}
          </span>
        ))}
      </div>
      {ROLLOUT.sites.map((s) => (
        <div
          key={s.site}
          className="grid grid-cols-[1.4fr_repeat(3,1fr)] border-b px-3 py-1.5 last:border-0"
        >
          <span>{s.site}</span>
          {models.map((m) => (
            <span
              key={m}
              className={cn(
                "text-right font-mono tabular-nums",
                s.models[m] === 0 && "text-muted-foreground/50"
              )}
            >
              {s.models[m] || "—"}
            </span>
          ))}
        </div>
      ))}
    </div>
  )
}

const FILTERS = ["all", "in progress", "rolled back", "healthy"] as const
type Filter = (typeof FILTERS)[number]

function DeviceTable() {
  const [filter, setFilter] = useState<Filter>("all")
  const rows = DEVICES.filter((d) =>
    filter === "all"
      ? true
      : filter === "in progress"
        ? ["downloading", "installing", "verifying", "waiting"].includes(
            d.status
          )
        : d.status === filter
  )
  return (
    <Card className="gap-0 py-0">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b px-4 py-2.5">
        <span className="text-sm font-medium">Devices · wave 2</span>
        <Segmented value={filter} options={FILTERS} onChange={setFilter} />
      </div>
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead className="pl-4">Device</TableHead>
            <TableHead className="hidden md:table-cell">Site · model</TableHead>
            <TableHead>Status</TableHead>
            <TableHead className="w-[22%]">Progress</TableHead>
            <TableHead className="hidden lg:table-cell">Reported</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((d) => (
            <TableRow key={d.id}>
              <TableCell className="pl-4">
                <Mono className="text-xs font-medium">{d.id}</Mono>
              </TableCell>
              <TableCell className="hidden text-xs text-muted-foreground md:table-cell">
                {d.site} · {d.model}
              </TableCell>
              <TableCell>
                <span
                  className={cn(
                    "flex items-center gap-1.5 text-xs font-medium",
                    DEVICE_CLS[d.status]
                  )}
                >
                  {d.status === "rolled back" && (
                    <Undo2Icon className="size-3" />
                  )}
                  {d.status === "healthy" && (
                    <CircleCheckIcon className="size-3" />
                  )}
                  {d.status}
                </span>
              </TableCell>
              <TableCell>
                <div className="h-1.5 overflow-hidden rounded-full bg-muted">
                  <div
                    className={cn(
                      "h-full rounded-full",
                      d.status === "rolled back"
                        ? "bg-destructive/60"
                        : d.status === "healthy"
                          ? "bg-success/70"
                          : "bg-foreground/70"
                    )}
                    style={{ width: `${d.progress}%` }}
                  />
                </div>
              </TableCell>
              <TableCell className="hidden max-w-[320px] lg:table-cell">
                <div
                  className="truncate text-xs text-muted-foreground"
                  title={d.detail}
                >
                  {d.detail}
                </div>
                <div className="text-[10px] text-muted-foreground/70">
                  {d.seen}
                </div>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
      <div className="flex items-center justify-between border-t px-4 py-2 text-[11px] text-muted-foreground">
        <span>
          Showing {rows.length} of 124 robots in wave 2. Statuses are reported
          by the OTA agent on each robot.
        </span>
        <Link to="/telemetry" className="hover:text-foreground">
          Logs for these devices →
        </Link>
      </div>
    </Card>
  )
}

function Timeline() {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Events from the target</CardTitle>
        <CardDescription>
          Reported back by the fleet integration as the rollout runs.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col">
        {ROLLOUT_EVENTS.map((e, i) => (
          <div key={e.at} className="relative flex gap-3 pb-3.5 last:pb-0">
            {i < ROLLOUT_EVENTS.length - 1 && (
              <div className="absolute top-3 left-[3.5px] h-full w-px bg-border" />
            )}
            <StatusDot
              className="z-10 mt-1.5"
              tone={
                e.kind === "error"
                  ? "destructive"
                  : e.kind === "warn"
                    ? "warning"
                    : e.kind === "ok"
                      ? "success"
                      : "muted"
              }
            />
            <div className="min-w-0 flex-1 text-xs">
              <div className="flex items-center gap-2">
                <Mono className="text-muted-foreground">{e.at}</Mono>
                <Mono className="font-medium">{e.source}</Mono>
              </div>
              <div className="mt-0.5 text-foreground/85">{e.text}</div>
            </div>
          </div>
        ))}
      </CardContent>
    </Card>
  )
}

export function ReleasesPage() {
  return (
    <Page>
      <PageHeader
        icon={PackageIcon}
        title="Releases & Deploy"
        badge={<PreviewBadge />}
        description="Releases are built from artifacts gittem already stores: firmware images, containers, binaries, ML models, apps. Signed, with an SBOM and a changelog from intents, and deployed to any target through integrations that report progress back."
        actions={
          <Button
            onClick={() => soon("Cutting a release from stored artifacts")}
          >
            <PackageIcon /> New release
          </Button>
        }
      />
      <PreviewBanner stage={3}>
        Deploy targets are integrations: the gittem OTA agent for robots,
        Mender, Balena or AWS IoT for edge devices, Argo CD or kubectl for
        Kubernetes, AWS ECS, and app store APIs. Each reports status per device
        or service.
      </PreviewBanner>

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Releases this month"
          value={14}
          hint="5 kinds of artifacts"
        />
        <Stat
          label="Active rollouts"
          icon={PauseCircleIcon}
          tone="warning"
          value={1}
          hint="robot-fw 2.4.0 · paused by a gate"
        />
        <Stat
          label="Deploy targets"
          value={DEPLOY_TARGETS.length}
          hint="1,326 devices · 53 services"
        />
        <Stat
          label="Signed & SBOM"
          icon={ShieldCheckIcon}
          tone="success"
          value="100%"
          hint="unsigned artifacts can't be deployed"
        />
      </div>

      <SectionTitle>Releases</SectionTitle>
      <Releases />

      <SectionTitle
        right={
          <div className="flex flex-wrap gap-2">
            <Button
              size="sm"
              variant="outline"
              render={<Link to="/telemetry" />}
            >
              <BotIcon /> Ask agent why
            </Button>
            <SoonButton size="sm" feature="Rolling back a fleet rollout">
              <Undo2Icon /> Roll back wave 2
            </SoonButton>
            <Button size="sm" onClick={() => soon("Resuming a paused rollout")}>
              <PlayIcon /> Resume
            </Button>
          </div>
        }
      >
        <span className="flex items-center gap-2">
          Rollout in progress ·{" "}
          <span className="text-foreground">{ROLLOUT.release}</span> →{" "}
          {ROLLOUT.target}
          <Pill className="border-warning/30 bg-warning/10 text-warning">
            auto-paused
          </Pill>
        </span>
      </SectionTitle>
      <Waves />

      <div className="grid gap-6 xl:grid-cols-[1fr_400px]">
        <div className="flex min-w-0 flex-col gap-6">
          <DeviceTable />
          <Timeline />
        </div>
        <div className="flex flex-col gap-6">
          <Card>
            <CardHeader>
              <CardTitle>Health gates</CardTitle>
              <CardDescription>
                Checked per wave from device telemetry. A failed gate pauses the
                rollout.
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-2.5">
              {ROLLOUT.gates.map((g) => (
                <div key={g.name} className="flex items-start gap-2.5 text-sm">
                  <CheckIcon status={g.status} className="mt-0.5" />
                  <div className="min-w-0">
                    <div className="font-medium">{g.name}</div>
                    <div
                      className={cn(
                        "text-xs",
                        g.status === "fail"
                          ? "text-destructive"
                          : "text-muted-foreground"
                      )}
                    >
                      {g.detail}
                    </div>
                  </div>
                </div>
              ))}
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle>Fleet</CardTitle>
              <CardDescription>
                Robots by site and model. Waves are drawn across sites and
                models.
              </CardDescription>
            </CardHeader>
            <CardContent>
              <FleetMap />
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle>Deploy targets</CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col divide-y">
              {DEPLOY_TARGETS.map((t) => (
                <div
                  key={t.name}
                  className="flex items-start gap-2.5 py-2 first:pt-0 last:pb-0"
                >
                  <StatusDot
                    className="mt-1.5"
                    tone={t.status === "healthy" ? "success" : "warning"}
                  />
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center justify-between gap-2 text-sm">
                      <span className="font-medium">{t.name}</span>
                      <span className="text-[11px] text-muted-foreground">
                        {t.status}
                      </span>
                    </div>
                    <div className="text-[11px] text-muted-foreground">
                      {t.via} · {t.detail}
                    </div>
                  </div>
                </div>
              ))}
              <div className="pt-2">
                <SoonButton size="sm" feature="Adding deploy targets">
                  Add target
                </SoonButton>
              </div>
            </CardContent>
          </Card>
        </div>
      </div>
    </Page>
  )
}
