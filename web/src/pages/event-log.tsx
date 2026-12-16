import { useState } from "react"
import { Link } from "react-router"
import {
  ArchiveRestoreIcon,
  BotIcon,
  BrainIcon,
  CheckCircle2Icon,
  FlagIcon,
  GitCommitHorizontalIcon,
  HistoryIcon,
  LinkIcon,
  RocketIcon,
  ScrollTextIcon,
  ShieldCheckIcon,
  TargetIcon,
  type LucideIcon,
} from "lucide-react"

import { Pill, Segmented } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader, SectionTitle } from "@/components/app/page"
import {
  PreviewBadge,
  PreviewBanner,
  SoonButton,
} from "@/components/app/preview"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import { BACKUPS, EVENTS, type EventKind } from "@/mock/review"

const KIND_ICON: Record<EventKind, LucideIcon> = {
  push: GitCommitHorizontalIcon,
  intent: TargetIcon,
  agent: BotIcon,
  deploy: RocketIcon,
  flag: FlagIcon,
  memory: BrainIcon,
}

const FILTERS = [
  "all",
  "push",
  "intent",
  "agent",
  "deploy",
  "flag",
  "memory",
] as const

export function EventLogPage() {
  const [filter, setFilter] = useState<(typeof FILTERS)[number]>("all")
  const shown =
    filter === "all" ? EVENTS : EVENTS.filter((e) => e.kind === filter)

  return (
    <Page>
      <PageHeader
        icon={ScrollTextIcon}
        title="Event log & Backups"
        badge={<PreviewBadge />}
        description="Everything is an append-only, signed and hash-chained event: pushes, intents, reviews, agent actions, deploys, flag changes and memory writes. It feeds the event bus and audit log, and makes any agent mistake undoable."
        actions={
          <SoonButton feature="Replaying events to integrations" stage={2}>
            <HistoryIcon /> Replay from…
          </SoonButton>
        }
      />
      <PreviewBanner>
        Teams and agents read the same log, filtered by repo, intent, agent or
        time.
      </PreviewBanner>

      <div className="grid gap-6 xl:grid-cols-[1fr_380px]">
        <div className="flex min-w-0 flex-col gap-3">
          <SectionTitle
            right={
              <span className="flex items-center gap-1.5 text-xs text-success">
                <ShieldCheckIcon className="size-3.5" /> chain verified to #
                {EVENTS[0].seq}
              </span>
            }
          >
            Event stream
          </SectionTitle>
          <Segmented
            value={filter}
            options={FILTERS}
            onChange={setFilter}
            className="self-start"
          />
          <Card className="gap-0 py-0">
            {shown.map((e) => {
              const Icon = KIND_ICON[e.kind]
              return (
                <div
                  key={e.seq}
                  className="flex items-center gap-3 border-b px-4 py-2.5 text-sm last:border-0"
                >
                  <Mono className="w-14 shrink-0 text-[11px] text-muted-foreground tabular-nums">
                    #{e.seq}
                  </Mono>
                  <Mono className="hidden w-16 shrink-0 text-[11px] text-muted-foreground tabular-nums sm:inline">
                    {e.at}
                  </Mono>
                  <Icon className="size-3.5 shrink-0 text-muted-foreground" />
                  <Mono className="w-32 shrink-0 truncate text-xs">
                    {e.actor}
                  </Mono>
                  <span className="min-w-0 flex-1 truncate text-[13px]">
                    {e.text}
                  </span>
                  <Link
                    to={`/intents/${e.ref}`}
                    className="hidden font-mono text-xs text-muted-foreground hover:text-foreground md:inline"
                  >
                    {e.ref}
                  </Link>
                  <span
                    className="hidden items-center gap-1 font-mono text-[11px] text-muted-foreground lg:flex"
                    title="hash of previous event + this event, signed by the hub"
                  >
                    <LinkIcon className="size-3" />
                    {e.hash}
                  </span>
                </div>
              )
            })}
          </Card>
        </div>

        <Card className="self-start">
          <CardHeader>
            <CardTitle className="flex items-center gap-2">
              <ArchiveRestoreIcon className="size-4 text-muted-foreground" />{" "}
              Backups
            </CardTitle>
            <CardDescription>{BACKUPS.target}</CardDescription>
          </CardHeader>
          <CardContent className="flex flex-col gap-3 text-sm">
            {[
              ["Last backup", BACKUPS.last],
              ["Retention", BACKUPS.retention],
              ["RPO · RTO", `${BACKUPS.rpo} · ${BACKUPS.rto}`],
            ].map(([k, v]) => (
              <div key={k} className="flex items-center justify-between gap-3">
                <span className="text-muted-foreground">{k}</span>
                <span className="text-right tabular-nums">{v}</span>
              </div>
            ))}
            <div className="flex items-start gap-2 rounded-lg border border-success/30 bg-success/[0.06] px-3 py-2">
              <CheckCircle2Icon className="mt-0.5 size-4 shrink-0 text-success" />
              <div>
                <div className="font-medium">Last tested restore</div>
                <div className="text-xs text-muted-foreground">
                  {BACKUPS.tested}
                </div>
              </div>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {BACKUPS.covers.map((c) => (
                <Pill key={c}>{c}</Pill>
              ))}
            </div>
            <SoonButton feature="Point-in-time recovery" stage={2}>
              <HistoryIcon /> Restore to point in time…
            </SoonButton>
            <div className="text-[11px] text-muted-foreground">
              Restore a repo, branch, intent or the whole hub. A backup that has
              never been restored doesn't count, so restores are tested on a
              schedule.
            </div>
          </CardContent>
        </Card>
      </div>
    </Page>
  )
}
