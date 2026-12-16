import { Link, useSearchParams } from "react-router"
import {
  AlertTriangleIcon,
  BotIcon,
  FlaskConicalIcon,
  UsersIcon,
  MessagesSquareIcon,
  PlusIcon,
  TerminalIcon,
} from "lucide-react"

import { Avatar, Pill } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader, SectionTitle } from "@/components/app/page"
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
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { cn } from "@/lib/utils"
import { AGENTS, CHANNEL, OVERLAP, SESSIONS } from "@/mock/work"
import { AgentEvals } from "./agent-evals"

export function AgentsPage() {
  const [params, setParams] = useSearchParams()
  const tab = params.get("tab") === "evals" ? "evals" : "agents"
  return (
    <Page>
      <PageHeader
        icon={BotIcon}
        title="Agents"
        badge={<PreviewBadge />}
        description="Bring any agent or bot. Each has an identity, scoped credentials, an autonomy level per risk zone and a track record that tunes that autonomy."
        actions={
          <SoonButton feature="Registering agents" variant="default">
            <PlusIcon /> Register agent
          </SoonButton>
        }
      />
      <PreviewBanner>
        In the live demo, the Nodes page already detects which coding agents are
        installed on each machine.
      </PreviewBanner>

      <Tabs
        value={tab}
        onValueChange={(v) => setParams(v === "evals" ? { tab: "evals" } : {})}
      >
        <TabsList>
          <TabsTrigger value="agents">
            <UsersIcon /> Agents
          </TabsTrigger>
          <TabsTrigger value="evals">
            <FlaskConicalIcon /> Evals
          </TabsTrigger>
        </TabsList>
      </Tabs>

      {tab === "evals" ? (
        <AgentEvals />
      ) : (
        <>
          <div className="flex items-start gap-3 rounded-xl border border-warning/30 bg-warning/[0.07] p-4">
            <AlertTriangleIcon className="mt-0.5 size-5 shrink-0 text-warning" />
            <div className="min-w-0 flex-1 text-sm">
              <div className="font-medium">Overlap detected</div>
              <div className="mt-0.5 text-muted-foreground">
                <Mono className="text-foreground">{OVERLAP.a.agent}</Mono> (
                {OVERLAP.a.intent}) and{" "}
                <Mono className="text-foreground">{OVERLAP.b.agent}</Mono> (
                {OVERLAP.b.intent}) both plan to edit{" "}
                <Mono className="text-warning">{OVERLAP.a.symbol}</Mono>.{" "}
                {OVERLAP.note.split(". ")[1]}
              </div>
            </div>
            <Button
              size="sm"
              variant="outline"
              onClick={() => soon("Overlap resolution")}
            >
              View channel
            </Button>
          </div>

          <div className="grid gap-6 xl:grid-cols-[1fr_420px]">
            <div className="flex flex-col gap-6">
              <Card className="py-0">
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead className="pl-4">Agent</TableHead>
                      <TableHead>Runtime · model</TableHead>
                      <TableHead>Autonomy</TableHead>
                      <TableHead className="pr-4 text-right">
                        Merged / reverted / escaped
                      </TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {AGENTS.map((a) => (
                      <TableRow key={a.name}>
                        <TableCell className="pl-4">
                          <div className="flex items-center gap-2.5">
                            <Avatar name={a.name} agent />
                            <div>
                              <div className="flex items-center gap-2 font-mono text-[13px] font-medium">
                                {a.name}
                                <StatusDot
                                  tone={
                                    a.status === "active"
                                      ? "success"
                                      : a.status === "idle"
                                        ? "muted"
                                        : "warning"
                                  }
                                />
                              </div>
                              <div className="text-xs text-muted-foreground">
                                {a.role}
                              </div>
                            </div>
                          </div>
                        </TableCell>
                        <TableCell className="text-xs">
                          <div>{a.runtime}</div>
                          <div className="text-muted-foreground">{a.model}</div>
                        </TableCell>
                        <TableCell>
                          <Pill
                            className={cn(
                              a.autonomy === "suggest" && "text-info",
                              a.autonomy === "medium-risk zones" &&
                                "text-warning"
                            )}
                          >
                            {a.autonomy}
                          </Pill>
                          <div className="mt-1 font-mono text-[11px] text-muted-foreground">
                            {a.zones.join(", ")}
                          </div>
                        </TableCell>
                        <TableCell className="pr-4 text-right font-mono text-xs tabular-nums">
                          <span className="text-success">
                            {a.record.merged}
                          </span>{" "}
                          /{" "}
                          <span className="text-warning">
                            {a.record.reverted}
                          </span>{" "}
                          /{" "}
                          <span
                            className={
                              a.record.escaped
                                ? "text-destructive"
                                : "text-muted-foreground"
                            }
                          >
                            {a.record.escaped}
                          </span>
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </Card>

              <div className="flex flex-col gap-3">
                <SectionTitle>Live sessions across nodes</SectionTitle>
                <div className="grid gap-3 md:grid-cols-2">
                  {SESSIONS.map((s) => (
                    <Card key={s.agent + s.intent} size="sm">
                      <CardContent className="flex flex-col gap-2">
                        <div className="flex items-center gap-2">
                          <Avatar name={s.agent} agent />
                          <Mono className="font-medium">{s.agent}</Mono>
                          <span className="text-xs text-muted-foreground">
                            on
                          </span>
                          <Link
                            to="/nodes"
                            className="font-mono text-xs text-primary hover:underline"
                          >
                            {s.node}
                          </Link>
                          <span className="ml-auto flex items-center gap-1.5 text-xs text-muted-foreground">
                            <StatusDot tone="success" pulse /> {s.status}
                          </span>
                        </div>
                        <div className="text-sm">{s.task}</div>
                        <div className="flex items-center gap-3 text-xs text-muted-foreground">
                          <Link
                            to={`/intents/${s.intent}`}
                            className="font-mono text-primary hover:underline"
                          >
                            {s.intent}
                          </Link>
                          <span>{s.started}</span>
                          <span>{s.tokens} tokens</span>
                          <Button
                            size="xs"
                            variant="ghost"
                            className="ml-auto"
                            onClick={() =>
                              soon("Open session terminal via Rex", 1)
                            }
                          >
                            <TerminalIcon /> Attach
                          </Button>
                        </div>
                      </CardContent>
                    </Card>
                  ))}
                </div>
              </div>
            </div>

            <Card className="self-start">
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  <MessagesSquareIcon className="size-4 text-primary" />{" "}
                  Agent-to-agent channel
                </CardTitle>
                <CardDescription>
                  <Mono>#overlap-int-142-int-146</Mono> · agents coordinate
                  directly; decisions land in memory.
                </CardDescription>
              </CardHeader>
              <CardContent className="flex flex-col gap-3">
                {CHANNEL.map((m, i) => (
                  <div key={i} className="flex gap-2.5">
                    <Avatar name={m.from} agent />
                    <div className="min-w-0">
                      <div className="flex items-center gap-2 text-xs">
                        <Mono
                          className={cn(
                            "font-medium",
                            m.from === "gittem" && "text-primary"
                          )}
                        >
                          {m.from}
                        </Mono>
                        <span className="text-muted-foreground">{m.at}</span>
                      </div>
                      <div className="text-sm text-foreground/90">{m.text}</div>
                    </div>
                  </div>
                ))}
              </CardContent>
            </Card>
          </div>
        </>
      )}
    </Page>
  )
}
