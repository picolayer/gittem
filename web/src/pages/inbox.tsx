import { useState } from "react"
import { Link } from "react-router"
import {
  AtSignIcon,
  BellRingIcon,
  CheckSquareIcon,
  FileTextIcon,
  HelpCircleIcon,
  InboxIcon,
  MoveRightIcon,
  ScrollTextIcon,
  ShieldAlertIcon,
} from "lucide-react"

import { Avatar } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader } from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  soon,
  SoonButton,
} from "@/components/app/preview"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { cn } from "@/lib/utils"
import { INBOX, STANDING_ORDERS, type InboxItem } from "@/mock/work"
import { NeedsChoice } from "./visual-choice"

const KIND_ICON = {
  approval: CheckSquareIcon,
  question: HelpCircleIcon,
  finding: ShieldAlertIcon,
  mention: AtSignIcon,
  handoff: MoveRightIcon,
  digest: FileTextIcon,
} satisfies Record<InboxItem["kind"], unknown>

const PRIO_CLS = {
  P0: "bg-destructive/15 text-destructive",
  P1: "bg-warning/15 text-warning",
  P2: "bg-info/15 text-info",
  P3: "bg-muted text-muted-foreground",
}

export function InboxPage() {
  const [tab, setTab] = useState<"me" | "agents">("me")
  const items = INBOX.filter((i) => i.audience === tab)

  return (
    <Page>
      <PageHeader
        icon={InboxIcon}
        title="Inbox"
        badge={<PreviewBadge />}
        description="One prioritized queue for humans and agents: approvals, questions, findings, handoffs and digests. You see what needs a human; agents see what needs them."
      />
      <PreviewBanner>
        Also delivered to Slack, the mobile app (stage 2) and Rex.
      </PreviewBanner>
      <div className="grid gap-6 xl:grid-cols-[1fr_380px]">
        <div className="flex flex-col gap-3">
          <Tabs value={tab} onValueChange={(v) => setTab(v as "me" | "agents")}>
            <TabsList>
              <TabsTrigger value="me">
                For me · {INBOX.filter((i) => i.audience === "me").length}
              </TabsTrigger>
              <TabsTrigger value="agents">
                For agents ·{" "}
                {INBOX.filter((i) => i.audience === "agents").length}
              </TabsTrigger>
            </TabsList>
          </Tabs>
          {items.map((it) => {
            const Icon = KIND_ICON[it.kind]
            return (
              <Card
                key={it.id}
                size="sm"
                className={cn(it.priority === "P0" && "ring-destructive/30")}
              >
                <CardContent className="flex gap-3">
                  <div className="flex flex-col items-center gap-2">
                    <span
                      className={cn(
                        "rounded px-1.5 py-0.5 font-mono text-[10px] font-semibold",
                        PRIO_CLS[it.priority]
                      )}
                    >
                      {it.priority}
                    </span>
                    <Icon className="size-4 text-muted-foreground" />
                  </div>
                  <div className="min-w-0 flex-1">
                    <div className="flex items-start justify-between gap-2">
                      <div className="font-medium">{it.title}</div>
                      <span className="text-xs whitespace-nowrap text-muted-foreground">
                        {it.age}
                      </span>
                    </div>
                    <p className="mt-0.5 text-sm text-muted-foreground">
                      {it.body}
                    </p>
                    <div className="mt-2.5 flex flex-wrap items-center gap-2">
                      <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
                        <Avatar
                          name={it.from}
                          agent={it.fromKind !== "human"}
                          className="size-5 text-[9px]"
                        />
                        {it.from}
                      </span>
                      {it.intent && (
                        <Link
                          to={`/intents/${it.intent}`}
                          className="font-mono text-xs text-primary hover:underline"
                        >
                          {it.intent}
                        </Link>
                      )}
                      <div className="flex-1" />
                      {it.actions.map((a, i) => (
                        <Button
                          key={a}
                          size="xs"
                          variant={i === 0 ? "default" : "outline"}
                          onClick={() => soon(`Inbox action: ${a}`)}
                        >
                          {a}
                        </Button>
                      ))}
                    </div>
                  </div>
                </CardContent>
              </Card>
            )
          })}
        </div>
        <div className="flex flex-col gap-4">
          <NeedsChoice />
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <AtSignIcon className="size-4 text-primary" /> Mention a bot
              </CardTitle>
              <CardDescription>
                Anywhere: intent threads, Slack, Linear, commit messages.
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-2 font-mono text-[12.5px]">
              {[
                ["@security-reviewer", "re-check this after the fix"],
                ["@test-writer", "add a test for REF-4"],
                ["@claude-impl", "try variant C as a wizard"],
              ].map(([b, t]) => (
                <div
                  key={b}
                  className="rounded-lg border bg-muted/30 px-3 py-2"
                >
                  <span className="text-primary">{b}</span> {t}
                </div>
              ))}
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <ScrollTextIcon className="size-4 text-primary" /> Standing
                orders
              </CardTitle>
              <CardDescription>
                Rules agents follow on their own, without a prompt.
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-2">
              {STANDING_ORDERS.map((o) => (
                <div
                  key={o.order}
                  className="rounded-lg border px-3 py-2 text-sm"
                >
                  <div className="flex items-center justify-between">
                    <Mono className="text-xs text-primary">{o.who}</Mono>
                    <span className="flex items-center gap-1 text-[11px] text-muted-foreground">
                      <BellRingIcon className="size-3" /> fired {o.fired}×
                    </span>
                  </div>
                  <div className="mt-0.5 text-muted-foreground">{o.order}</div>
                </div>
              ))}
              <SoonButton size="sm" feature="Standing orders">
                Add standing order
              </SoonButton>
            </CardContent>
          </Card>
        </div>
      </div>
    </Page>
  )
}
