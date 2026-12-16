import { useState } from "react"
import { Link } from "react-router"
import {
  AppWindowIcon,
  BotIcon,
  CableIcon,
  ExternalLinkIcon,
  EyeIcon,
  FileTextIcon,
  GlobeIcon,
  LayoutDashboardIcon,
  LockIcon,
  ShapesIcon,
  Share2Icon,
  UploadIcon,
  UsersIcon,
  type LucideIcon,
} from "lucide-react"

import { Avatar, Pill } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader, Stat } from "@/components/app/page"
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
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { num } from "@/lib/format"
import { cn } from "@/lib/utils"
import {
  APPS,
  type AppKind,
  type HostedApp,
  type Visibility,
} from "@/mock/apps"

const KIND_ICON: Record<AppKind, LucideIcon> = {
  dashboard: LayoutDashboardIcon,
  app: AppWindowIcon,
  report: FileTextIcon,
  artifact: ShapesIcon,
}

const VIS_META: Record<Visibility, { icon: LucideIcon; cls: string }> = {
  private: { icon: LockIcon, cls: "" },
  team: { icon: UsersIcon, cls: "border-info/30 text-info" },
  org: { icon: GlobeIcon, cls: "border-primary/30 text-primary" },
}

function VisibilityPill({ v }: { v: Visibility }) {
  const m = VIS_META[v]
  return (
    <Pill className={cn("gap-1", m.cls)}>
      <m.icon className="size-3" /> {v}
    </Pill>
  )
}

function AppDetail({ app }: { app: HostedApp }) {
  const Icon = KIND_ICON[app.kind]
  return (
    <Card className="lg:sticky lg:top-6">
      <CardHeader>
        <div className="flex items-start gap-3">
          <div className="flex size-10 shrink-0 items-center justify-center rounded-xl border bg-primary/10 text-primary">
            <Icon className="size-5" />
          </div>
          <div className="min-w-0 flex-1">
            <CardTitle className="truncate">{app.name}</CardTitle>
            <CardDescription className="font-mono text-xs">
              {app.id}.apps.acme.gittem.dev
            </CardDescription>
          </div>
          <VisibilityPill v={app.visibility} />
        </div>
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        <p className="text-sm text-muted-foreground">{app.description}</p>

        {/* Faux preview */}
        <div className="overflow-hidden rounded-lg border">
          <div className="flex items-center gap-1.5 border-b bg-muted/40 px-3 py-1.5">
            <span className="size-2 rounded-full bg-muted-foreground/30" />
            <span className="size-2 rounded-full bg-muted-foreground/30" />
            <span className="size-2 rounded-full bg-muted-foreground/30" />
            <span className="ml-2 truncate font-mono text-[10px] text-muted-foreground">
              {app.name}
            </span>
          </div>
          <div className="gm-grid-bg grid grid-cols-3 gap-2 p-3">
            {app.preview.map((p) => (
              <div key={p.label} className="rounded-md border bg-card p-2">
                <div className="truncate text-[10px] text-muted-foreground">
                  {p.label}
                </div>
                <div
                  className={cn(
                    "text-lg font-semibold tabular-nums",
                    p.tone === "success" && "text-success",
                    p.tone === "warning" && "text-warning",
                    p.tone === "destructive" && "text-destructive"
                  )}
                >
                  {p.value}
                </div>
              </div>
            ))}
          </div>
        </div>

        <div className="grid grid-cols-2 gap-3 text-xs">
          <div>
            <div className="text-muted-foreground">Owner</div>
            <div className="mt-1 flex items-center gap-1.5">
              <Avatar
                name={app.owner}
                agent={app.ownerKind === "agent"}
                className="size-5 text-[9px]"
              />
              <Mono>{app.owner}</Mono>
            </div>
          </div>
          <div>
            <div className="text-muted-foreground">Linked to</div>
            <div className="mt-1 flex items-center gap-2">
              <Mono>{app.repo}</Mono>
              {app.intent && (
                <Link
                  to={`/intents/${app.intent}`}
                  className="font-mono text-primary hover:underline"
                >
                  {app.intent}
                </Link>
              )}
            </div>
          </div>
          <div>
            <div className="text-muted-foreground">Runs on</div>
            <div className="mt-1 font-mono">{app.runsOn}</div>
          </div>
          <div>
            <div className="text-muted-foreground">Views · updated</div>
            <div className="mt-1">
              {num(app.views)} · {app.updated}
            </div>
          </div>
        </div>

        <div className="flex flex-col gap-1.5">
          <div className="text-xs text-muted-foreground">
            Live data connectors (read-only, scoped secrets)
          </div>
          <div className="flex flex-wrap gap-1">
            {app.connectors.map((c) => (
              <Pill key={c} className="gap-1">
                <CableIcon className="size-3" /> {c}
              </Pill>
            ))}
          </div>
        </div>

        <div className="flex flex-wrap gap-2 border-t pt-3">
          <SoonButton
            size="sm"
            variant="default"
            feature="Hosted internal apps"
          >
            <ExternalLinkIcon /> Open
          </SoonButton>
          <SoonButton size="sm" feature="Sharing apps and artifacts">
            <Share2Icon /> Share
          </SoonButton>
          <SoonButton size="sm" variant="ghost" feature="App access settings">
            <LockIcon /> Access
          </SoonButton>
        </div>
      </CardContent>
    </Card>
  )
}

export function AppsPage() {
  const [selected, setSelected] = useState(APPS[0].id)
  const app = APPS.find((a) => a.id === selected) ?? APPS[0]
  const byAgents = APPS.filter((a) => a.ownerKind === "agent").length
  const views = APPS.reduce((a, x) => a + x.views, 0)
  const connectors = new Set(APPS.flatMap((a) => a.connectors)).size

  return (
    <Page>
      <PageHeader
        icon={AppWindowIcon}
        title="Apps & Artifacts"
        badge={<PreviewBadge />}
        description="Host and share the internal tools people and agents make along the way: dashboards, reports, small internal apps and one-off artifacts. Each one stays linked to the intent and repo it came from."
        actions={
          <>
            <SoonButton feature="Sharing apps and artifacts">
              <Share2Icon /> Share
            </SoonButton>
            <SoonButton
              feature="Publishing from an agent session"
              variant="default"
            >
              <UploadIcon /> Publish from agent
            </SoonButton>
          </>
        }
      />
      <PreviewBanner>
        Apps run on the same nodes and cloud as your jobs, with scoped,
        read-only secrets from Secrets & Env. Agents publish with one MCP call;
        people share with a link.
      </PreviewBanner>

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Published"
          icon={AppWindowIcon}
          tone="primary"
          value={APPS.length}
          hint="dashboards, apps, reports, artifacts"
        />
        <Stat
          label="Made by agents"
          icon={BotIcon}
          tone="primary"
          value={byAgents}
          hint={`${APPS.length - byAgents} by people`}
        />
        <Stat
          label="Views (30d)"
          icon={EyeIcon}
          value={num(views)}
          hint="across team and org"
        />
        <Stat
          label="Data connectors"
          icon={CableIcon}
          tone="success"
          value={connectors}
          hint="all read-only, brokered creds"
        />
      </div>

      <div className="grid gap-6 lg:grid-cols-[1fr_400px]">
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="pl-4">Name</TableHead>
                <TableHead>Owner</TableHead>
                <TableHead>Linked</TableHead>
                <TableHead>Visibility</TableHead>
                <TableHead>Connectors</TableHead>
                <TableHead className="text-right">Views</TableHead>
                <TableHead className="pr-4 text-right">Updated</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {APPS.map((a) => {
                const Icon = KIND_ICON[a.kind]
                return (
                  <TableRow
                    key={a.id}
                    onClick={() => setSelected(a.id)}
                    data-state={a.id === selected ? "selected" : undefined}
                    className="cursor-pointer"
                  >
                    <TableCell className="pl-4">
                      <div className="flex items-center gap-2.5">
                        <Icon className="size-4 shrink-0 text-muted-foreground" />
                        <div className="min-w-0">
                          <div className="font-medium">{a.name}</div>
                          <div className="text-xs text-muted-foreground">
                            {a.kind}
                          </div>
                        </div>
                      </div>
                    </TableCell>
                    <TableCell>
                      <div className="flex items-center gap-1.5">
                        <Avatar
                          name={a.owner}
                          agent={a.ownerKind === "agent"}
                          className="size-5 text-[9px]"
                        />
                        <Mono className="text-xs">{a.owner}</Mono>
                      </div>
                    </TableCell>
                    <TableCell className="font-mono text-xs text-muted-foreground">
                      {a.intent ?? a.repo}
                    </TableCell>
                    <TableCell>
                      <VisibilityPill v={a.visibility} />
                    </TableCell>
                    <TableCell className="text-xs text-muted-foreground">
                      {a.connectors.join(", ")}
                    </TableCell>
                    <TableCell className="text-right font-mono text-xs tabular-nums">
                      {num(a.views)}
                    </TableCell>
                    <TableCell className="pr-4 text-right text-xs text-muted-foreground">
                      {a.updated}
                    </TableCell>
                  </TableRow>
                )
              })}
            </TableBody>
          </Table>
          <div className="flex items-center justify-between border-t px-4 py-3 text-xs text-muted-foreground">
            <span>
              Agents can publish any HTML, chart or small app from a session.
            </span>
            <button
              onClick={() => soon("App templates")}
              className="text-primary hover:underline"
            >
              Browse templates
            </button>
          </div>
        </Card>
        <AppDetail app={app} />
      </div>
    </Page>
  )
}
