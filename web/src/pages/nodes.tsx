import { useEffect, useState } from "react"
import { Link, useLocation } from "react-router"
import {
  ArrowDownIcon,
  BotIcon,
  BoxIcon,
  BrushCleaningIcon,
  CameraIcon,
  ContainerIcon,
  HammerIcon,
  HardDriveIcon,
  LockIcon,
  PackageIcon,
  CpuIcon,
  DatabaseZapIcon,
  FolderIcon,
  MoveRightIcon,
  PlusIcon,
  PowerIcon,
  RefreshCwIcon,
  RouteIcon,
  ShieldIcon,
  WrenchIcon,
  XIcon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { sortNodes, useHub } from "@/api/store"
import type { Node, NodeKind } from "@/api/types"
import { GithubIcon } from "@/components/app/brand-icons"
import { CopyBlock } from "@/components/app/copy"
import {
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
} from "@/components/app/page"
import {
  PreviewBadge,
  PreviewOnly,
  soon,
  SoonButton,
} from "@/components/app/preview"
import {
  DiskBar,
  NodeKindIcon,
  NodeUsage,
  StatusDot,
} from "@/components/app/status"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Switch } from "@/components/ui/switch"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { showError } from "@/lib/errors"
import { disk, timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"
import {
  CACHE_PEER,
  CLEANUP_POLICY,
  DISK_CLEANUP,
  FOLLOW_ME,
  PLACEMENT_POLICY,
  type CleanupKind,
} from "@/mock/fabric"

function AddNodeDialog() {
  const hub = useHub((s) => s.hub)
  const [name, setName] = useState("mac-mini")
  const [kind, setKind] = useState<NodeKind>("desktop")
  const host =
    typeof window !== "undefined" ? window.location.host : "127.0.0.1:7420"
  const hubUrl = `http://${host}`
  const token = hub?.token_hint ? `<token ${hub.token_hint}>` : "<token>"

  return (
    <Dialog>
      <DialogTrigger render={<Button />}>
        <PlusIcon /> Add node
      </DialogTrigger>
      <DialogContent className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>Add a node to the fabric</DialogTitle>
          <DialogDescription>
            Nodes connect outbound to the hub, so no port forwarding or public
            IP is needed. Use the token the hub printed at startup.
          </DialogDescription>
        </DialogHeader>
        <div className="grid grid-cols-2 gap-3">
          <div className="flex flex-col gap-1.5">
            <Label htmlFor="node-name">Name</Label>
            <Input
              id="node-name"
              value={name}
              onChange={(e) => setName(e.target.value.replace(/\s+/g, "-"))}
              className="font-mono"
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <Label>Kind</Label>
            <div className="flex gap-1">
              {(
                ["laptop", "desktop", "server", "cloud"] satisfies NodeKind[]
              ).map((k) => (
                <Button
                  key={k}
                  size="icon"
                  variant={kind === k ? "default" : "outline"}
                  onClick={() => setKind(k)}
                  aria-label={k}
                  title={k}
                >
                  <NodeKindIcon kind={k} />
                </Button>
              ))}
            </div>
          </div>
        </div>
        <Tabs defaultValue="machine">
          <TabsList>
            <TabsTrigger value="machine">This machine</TabsTrigger>
            <TabsTrigger value="docker">Cloud (Docker)</TabsTrigger>
          </TabsList>
          <TabsContent value="machine" className="flex flex-col gap-3 pt-2">
            <CopyBlock
              label="1 · install (single binary)"
              text={
                "cargo install --path crates/gm   # from the gittem repo (single binary)"
              }
            />
            <CopyBlock
              label="2 · join the hub"
              text={`gm node --hub ${hubUrl} --token ${token} --name ${name || "my-node"} --kind ${kind}`}
            />
            <p className="text-xs text-muted-foreground">
              Add <Mono>--workdir ~/src/acme-api</Mono> to run jobs in an
              existing checkout. Without it, jobs sync a repo snapshot from the
              hub.
            </p>
          </TabsContent>
          <TabsContent value="docker" className="flex flex-col gap-3 pt-2">
            <CopyBlock
              label="run anywhere Docker runs (Fly, Hetzner, a VPS…)"
              text={`docker build -f deploy/cloud-node/Dockerfile -t gittem/node .\ndocker run -d --rm --name gittem-${name || "cloud-1"} gittem/node \\\n  --hub ${hubUrl.replace(/\/\/(127\.0\.0\.1|localhost)/, "//host.docker.internal")} \\\n  --token ${token} --name ${name || "cloud-1"}`}
            />
            <p className="text-xs text-muted-foreground">
              Cloud nodes don't need a checkout: they pull a snapshot of the
              repo from the hub for each job.
            </p>
          </TabsContent>
        </Tabs>
      </DialogContent>
    </Dialog>
  )
}

async function remove(n: Node) {
  try {
    await api.removeNode(n.id)
    toast(`Removed ${n.name}`, {
      description: "It comes back if its gm node connects again.",
    })
  } catch (e) {
    showError("Couldn't remove the node", e)
  }
}

function NodeCard({
  n,
  now,
  highlighted,
}: {
  n: Node
  now: number
  highlighted: boolean
}) {
  const online = n.status === "online"
  return (
    <Card
      id={n.id}
      className={cn(
        "scroll-mt-20 gap-4 transition-all",
        !online && "opacity-65",
        highlighted && "ring-2 ring-primary/60"
      )}
    >
      <CardHeader className="gap-0">
        <div className="flex flex-wrap items-start gap-3 sm:flex-nowrap">
          <div
            className={cn(
              "flex size-11 shrink-0 items-center justify-center rounded-xl border",
              online
                ? "bg-primary/10 text-primary"
                : "bg-muted text-muted-foreground"
            )}
          >
            <NodeKindIcon kind={n.kind} className="size-5" />
          </div>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              <CardTitle className="max-w-full truncate text-base">
                {n.name}
              </CardTitle>
              <span
                className={cn(
                  "flex items-center gap-1.5 rounded-full px-2 py-px text-[11px] font-medium",
                  online
                    ? "bg-success/10 text-success"
                    : "bg-muted text-muted-foreground"
                )}
              >
                <StatusDot
                  label={null}
                  tone={online ? "success" : "muted"}
                  pulse={online}
                />
                {n.status}
              </span>
              {n.hub && <Badge variant="secondary">hub</Badge>}
            </div>
            <CardDescription className="truncate">
              <span className="capitalize">{n.kind}</span> · {n.hostname}
            </CardDescription>
          </div>
          {/* On a phone it has its own line, so the name keeps its room. */}
          <div className="flex w-full justify-between gap-3 text-[11px] text-muted-foreground sm:block sm:w-auto sm:shrink-0 sm:text-right">
            <div className="truncate font-mono">v{n.version}</div>
            <div>
              {online
                ? `up ${timeAgo(n.connected_at, now).replace(" ago", "")}`
                : `seen ${timeAgo(n.last_seen, now)}`}
            </div>
          </div>
        </div>
      </CardHeader>
      <CardContent className="flex flex-col gap-4">
        <div className="grid grid-cols-3 gap-2 text-xs">
          <div className="rounded-lg bg-muted/50 px-2.5 py-1.5">
            <div className="text-muted-foreground">OS</div>
            <div className="truncate font-medium">{n.os}</div>
          </div>
          <div className="rounded-lg bg-muted/50 px-2.5 py-1.5">
            <div className="text-muted-foreground">Arch</div>
            <div className="truncate font-mono font-medium">{n.arch}</div>
          </div>
          <div className="rounded-lg bg-muted/50 px-2.5 py-1.5">
            <div className="text-muted-foreground">Load</div>
            <div className="font-mono font-medium tabular-nums">
              {online ? n.load.toFixed(2) : "—"}
            </div>
          </div>
        </div>
        <div className="grid grid-cols-2 gap-4">
          {online ? (
            <NodeUsage node={n} />
          ) : (
            <DiskBar node={n} className="col-span-2" />
          )}
        </div>
        <div className="flex flex-col gap-2">
          <div className="flex flex-wrap items-center gap-1">
            <BotIcon className="mr-1 size-3.5 text-muted-foreground" />
            {n.agents.length === 0 && (
              <span className="text-xs text-muted-foreground">
                No coding agents detected
              </span>
            )}
            {n.agents.map((a) => (
              <Badge key={a} className="bg-primary/15 text-primary">
                {a}
              </Badge>
            ))}
          </div>
          <div className="flex flex-wrap items-center gap-1">
            <WrenchIcon className="mr-1 size-3.5 text-muted-foreground" />
            {n.tools.map((t) => (
              <Badge
                key={t}
                variant="outline"
                className="font-mono text-[11px]"
              >
                {t}
              </Badge>
            ))}
            {n.labels.map((l) => (
              <Badge key={l} variant="secondary" className="text-[11px]">
                #{l}
              </Badge>
            ))}
          </div>
        </div>
        <div className="flex items-center justify-between gap-2 border-t pt-3 text-xs">
          <div className="flex min-w-0 items-center gap-1.5 text-muted-foreground">
            <FolderIcon className="size-3.5 shrink-0" />
            {n.runs_jobs === false && online ? (
              <span>
                runs the hub; start <Mono>gm node</Mono> here to run jobs
              </span>
            ) : n.workdir ? (
              <Mono className="truncate">{n.workdir}</Mono>
            ) : (
              <span>syncs snapshots from hub</span>
            )}
          </div>
          {n.running_jobs > 0 ? (
            <Link
              to="/jobs"
              className="font-medium whitespace-nowrap text-info"
            >
              {n.running_jobs} job{n.running_jobs > 1 ? "s" : ""} running
            </Link>
          ) : online ? (
            n.runs_jobs !== false && (
              <span className="whitespace-nowrap text-muted-foreground">
                idle
              </span>
            )
          ) : (
            <Button size="xs" variant="ghost" onClick={() => void remove(n)}>
              <XIcon /> Remove
            </Button>
          )}
        </div>
      </CardContent>
    </Card>
  )
}

const CLEANUP_ICON: Record<CleanupKind, typeof BoxIcon> = {
  snapshots: CameraIcon,
  workspaces: FolderIcon,
  "build-cache": HammerIcon,
  node_modules: PackageIcon,
  docker: ContainerIcon,
}

function DiskPanel({ nodes }: { nodes: Node[] }) {
  const liveGittem = nodes.reduce((a, n) => a + (n.gittem_used_mb ?? 0), 0)
  const reclaimable = DISK_CLEANUP.reduce(
    (a, g) => a + g.items.reduce((b, i) => b + i.size_mb, 0),
    0
  )
  return (
    <>
      <SectionTitle className="mt-2">
        <span className="flex items-center gap-2">
          Disk & workspaces <PreviewBadge />
        </span>
      </SectionTitle>
      <div className="grid gap-4 lg:grid-cols-3">
        <Card className="lg:col-span-2">
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <HardDriveIcon className="size-4 text-primary" /> Cleanup
              suggestions
            </CardTitle>
            <CardDescription>
              gittem uses{" "}
              <span className="font-mono text-foreground">
                {liveGittem > 0 ? disk(liveGittem) : "—"}
              </span>{" "}
              across connected nodes (live). About{" "}
              <span className="font-mono text-foreground">
                {disk(reclaimable)}
              </span>{" "}
              is safe to reclaim (sample data).
            </CardDescription>
          </CardHeader>
          <CardContent className="grid gap-4 md:grid-cols-3">
            {DISK_CLEANUP.map((g) => {
              const total = g.items.reduce((a, i) => a + i.size_mb, 0)
              return (
                <div
                  key={g.node}
                  className="flex flex-col gap-2 rounded-lg border bg-muted/20 p-3"
                >
                  <div className="flex items-center gap-2">
                    <NodeKindIcon
                      kind={g.kind}
                      className="size-4 text-muted-foreground"
                    />
                    <span className="font-medium">{g.node}</span>
                    <span className="ml-auto font-mono text-xs text-warning tabular-nums">
                      {disk(total)}
                    </span>
                  </div>
                  {g.items.map((i) => {
                    const Icon = CLEANUP_ICON[i.kind]
                    return (
                      <div
                        key={i.what + i.detail}
                        className="flex items-start gap-2 rounded-md bg-card px-2.5 py-2 text-xs"
                      >
                        <Icon className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" />
                        <div className="min-w-0 flex-1">
                          <div className="font-medium">{i.what}</div>
                          <div className="text-muted-foreground">
                            {i.detail}
                          </div>
                        </div>
                        <span className="font-mono whitespace-nowrap tabular-nums">
                          {disk(i.size_mb)}
                        </span>
                      </div>
                    )
                  })}
                  <SoonButton
                    size="sm"
                    variant="ghost"
                    feature={`Clean up ${g.node}`}
                    stage={1}
                    className="mt-auto"
                  >
                    <BrushCleaningIcon /> Clean {g.node}
                  </SoonButton>
                </div>
              )
            })}
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <BrushCleaningIcon className="size-4 text-primary" /> Cleanup
              policy
            </CardTitle>
            <CardDescription>
              Applied on every node, nightly and when free space drops under
              15%.
            </CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-2">
            {CLEANUP_POLICY.map((p) => (
              <div
                key={p.rule}
                className={cn(
                  "flex items-start gap-2.5 rounded-lg border px-3 py-2",
                  p.guard
                    ? "border-success/30 bg-success/[0.06]"
                    : "bg-muted/30"
                )}
              >
                {p.guard ? (
                  <LockIcon className="mt-0.5 size-3.5 shrink-0 text-success" />
                ) : (
                  <BoxIcon className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" />
                )}
                <div className="min-w-0">
                  <div className="text-sm font-medium">{p.rule}</div>
                  <div className="text-xs text-muted-foreground">
                    {p.detail}
                  </div>
                </div>
              </div>
            ))}
            <div className="mt-2 flex flex-wrap gap-2">
              <SoonButton
                variant="default"
                feature="Clean workspaces on all nodes"
                stage={1}
                className="flex-1"
              >
                <BrushCleaningIcon /> Clean workspaces on all nodes
              </SoonButton>
              <SoonButton size="sm" feature="Cleanup policy editor" stage={1}>
                Edit policy
              </SoonButton>
            </div>
          </CardContent>
        </Card>
      </div>
    </>
  )
}

export function NodesPage() {
  const nodesMap = useHub((s) => s.nodes)
  const hubDown = useHub((s) => s.connection === "down" && s.hub === null)
  const now = useNow(5000)
  const { hash } = useLocation()
  const target = hash.slice(1)
  const nodes = sortNodes(nodesMap)
  const online = nodes.filter((n) => n.status === "online").length
  const [policy, setPolicy] = useState(true)

  useEffect(() => {
    if (!target) return
    document
      .getElementById(target)
      ?.scrollIntoView({ behavior: "smooth", block: "center" })
  }, [target, nodes.length])

  return (
    <Page>
      <PageHeader
        title="Nodes"
        badge={
          <Badge variant="secondary" className="font-mono">
            {online}/{nodes.length} online
          </Badge>
        }
        actions={
          <>
            <SoonButton feature="Wake-on-LAN" stage={1}>
              <PowerIcon /> Wake on LAN
            </SoonButton>
            <AddNodeDialog />
          </>
        }
      />

      {nodes.length === 0 ? (
        <EmptyState
          icon={CpuIcon}
          title={hubDown ? "Waiting for the hub" : "No nodes connected"}
        >
          {hubDown ? (
            "Nodes appear here as soon as the hub is reachable."
          ) : (
            <>
              Click <b>Add node</b> for the one-line join command.
            </>
          )}
        </EmptyState>
      ) : (
        <div className="grid gap-4 md:grid-cols-2 2xl:grid-cols-3">
          {nodes.map((n) => (
            <NodeCard
              key={n.id}
              n={n}
              now={now}
              highlighted={n.id === target}
            />
          ))}
        </div>
      )}

      <PreviewOnly>
        <DiskPanel nodes={nodes} />

        <SectionTitle className="mt-2">
          <span className="flex items-center gap-2">
            Fabric controls <PreviewBadge />
          </span>
        </SectionTitle>
        <div className="grid gap-4 lg:grid-cols-3">
          <Card className="lg:col-span-2">
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <RouteIcon className="size-4 text-primary" /> Placement policy
              </CardTitle>
              <CardDescription>
                Where new work runs when you pick <Mono>Auto</Mono>. The demo
                hub applies a simple version (idle, always-on, has the tool);
                the full policy engine is next.
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-2">
              {PLACEMENT_POLICY.map((p, i) => (
                <div key={p.rank} className="flex flex-col items-stretch">
                  <div className="flex items-center gap-3 rounded-lg border bg-muted/30 px-3 py-2.5">
                    <span className="flex size-6 items-center justify-center rounded-md bg-primary/15 font-mono text-xs font-semibold text-primary">
                      {p.rank}
                    </span>
                    <NodeKindIcon
                      kind={p.kind}
                      className="size-4 text-muted-foreground"
                    />
                    <div className="min-w-0 flex-1">
                      <div className="text-sm font-medium">{p.rule}</div>
                      <div className="text-xs text-muted-foreground">
                        {p.detail}
                      </div>
                    </div>
                    {p.rank === 4 && (
                      <ShieldIcon className="size-4 text-success" />
                    )}
                  </div>
                  {i < PLACEMENT_POLICY.length - 1 && (
                    <ArrowDownIcon className="mx-auto my-0.5 size-3 text-muted-foreground/50" />
                  )}
                </div>
              ))}
              <div className="mt-2 flex items-center justify-between">
                <div className="flex items-center gap-2 text-sm">
                  <Switch
                    checked={policy}
                    onCheckedChange={(v) => {
                      setPolicy(v)
                      soon("Custom placement policies", 1)
                    }}
                  />
                  Enforce policy for agent sessions
                </div>
                <SoonButton
                  size="sm"
                  feature="Placement policy editor"
                  stage={1}
                >
                  Edit compute.yaml
                </SoonButton>
              </div>
            </CardContent>
          </Card>

          <div className="flex flex-col gap-4">
            <Card size="sm">
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  <DatabaseZapIcon className="size-4 text-primary" /> Cache peer
                </CardTitle>
                <CardDescription>
                  Nodes share build and dependency caches over the fabric.
                </CardDescription>
              </CardHeader>
              <CardContent className="grid grid-cols-2 gap-3">
                <div>
                  <div className="text-2xl font-semibold tabular-nums">
                    {Math.round(CACHE_PEER.hitRate * 100)}%
                  </div>
                  <div className="text-xs text-muted-foreground">
                    hit rate (7d)
                  </div>
                </div>
                <div>
                  <div className="text-2xl font-semibold tabular-nums">
                    {CACHE_PEER.saved}
                  </div>
                  <div className="text-xs text-muted-foreground">
                    compute saved
                  </div>
                </div>
                <div className="col-span-2 text-xs text-muted-foreground">
                  {CACHE_PEER.served} served ·{" "}
                  {CACHE_PEER.entries.toLocaleString()} entries · peers{" "}
                  {CACHE_PEER.peers.join(", ")}
                </div>
              </CardContent>
            </Card>

            <Card size="sm">
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  <MoveRightIcon className="size-4 text-primary" /> Follow-me
                  sessions
                </CardTitle>
                <CardDescription>
                  Close the lid; the agent session resumes on another node.
                </CardDescription>
              </CardHeader>
              <CardContent className="flex flex-col gap-2">
                {FOLLOW_ME.map((f) => (
                  <div
                    key={f.session}
                    className="rounded-lg border bg-muted/30 p-2.5 text-xs"
                  >
                    <div className="font-medium">{f.session}</div>
                    <div className="mt-1 flex items-center gap-1.5 font-mono text-muted-foreground">
                      {f.from} <MoveRightIcon className="size-3" />{" "}
                      <span className="text-primary">{f.to}</span>
                      <span className="ml-auto font-sans">{f.when}</span>
                    </div>
                  </div>
                ))}
                <SoonButton size="sm" feature="Follow-me sessions" stage={1}>
                  <RefreshCwIcon /> Configure handoff
                </SoonButton>
              </CardContent>
            </Card>

            <Card size="sm">
              <CardContent className="flex items-center gap-3">
                <GithubIcon className="size-5" />
                <div className="flex-1">
                  <div className="text-sm font-medium">
                    Use as GitHub Actions runner
                  </div>
                  <div className="text-xs text-muted-foreground">
                    Same env and cache as local runs
                  </div>
                </div>
                <Switch
                  checked={false}
                  onCheckedChange={() =>
                    soon("Nodes as GitHub Actions runners", 1)
                  }
                />
              </CardContent>
            </Card>
          </div>
        </div>
      </PreviewOnly>
    </Page>
  )
}
