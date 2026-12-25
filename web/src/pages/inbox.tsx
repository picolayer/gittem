import { useEffect, useRef, useState } from "react"
import { Link, useNavigate, useSearchParams } from "react-router"
import {
  BellIcon,
  CheckIcon,
  CircleXIcon,
  ClockIcon,
  CpuIcon,
  FootprintsIcon,
  GitMergeIcon,
  GitPullRequestIcon,
  HardDriveIcon,
  InboxIcon,
  KeyRoundIcon,
  MailIcon,
  MegaphoneIcon,
  MessageSquareIcon,
  ServerCrashIcon,
  ShieldAlertIcon,
  Undo2Icon,
  type LucideIcon,
} from "lucide-react"

import { useHub } from "@/api/store"
import type {
  InboxItem,
  InboxKind,
  InboxPriority,
  InboxState,
} from "@/api/types"
import { useInbox } from "@/api/use-inbox"
import {
  DocsLink,
  EmptyState,
  Page,
  PageHeader,
  SectionTitle,
} from "@/components/app/page"
import { RequestRow, useSecretRequests } from "@/components/app/secret-requests"
import { Button } from "@/components/ui/button"
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu"
import { Kbd } from "@/components/ui/kbd"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { timeAgo } from "@/lib/format"
import { oneOf } from "@/lib/params"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"

const ICON: Record<InboxKind, LucideIcon> = {
  secret_approval: KeyRoundIcon,
  service_died: ServerCrashIcon,
  disk: HardDriveIcon,
  ci_failed: CircleXIcon,
  review: MessageSquareIcon,
  conflict: GitMergeIcon,
  ready_to_merge: GitPullRequestIcon,
  node_offline: CpuIcon,
  message: MailIcon,
  left_behind: FootprintsIcon,
  credential: ShieldAlertIcon,
  feedback: MegaphoneIcon,
}

const GROUPS: { priority: InboxPriority; label: string; tone: string }[] = [
  { priority: "urgent", label: "Now", tone: "text-destructive" },
  { priority: "normal", label: "Soon", tone: "text-warning" },
  {
    priority: "low",
    label: "When you have time",
    tone: "text-muted-foreground",
  },
]

const STATES = ["open", "snoozed", "done"] as const
const LABEL: Record<InboxState, string> = {
  open: "Open",
  snoozed: "Snoozed",
  done: "Done",
}

/** 9:00 in `days` days. */
function morning(days: number): number {
  const d = new Date()
  d.setDate(d.getDate() + days)
  return d.setHours(9, 0, 0, 0)
}

const SNOOZE: { label: string; until: () => number }[] = [
  { label: "For an hour", until: () => Date.now() + 3600_000 },
  { label: "Until tomorrow", until: () => morning(1) },
  {
    label: "Until Monday",
    until: () => morning((8 - new Date().getDay()) % 7 || 7),
  },
]

/** The rows' links, in the order they are on the page. */
const rows = (list: HTMLElement | null) => [
  ...(list?.querySelectorAll<HTMLElement>("[data-item]") ?? []),
]

function Row({ item, now }: { item: InboxItem; now: number }) {
  const navigate = useNavigate()
  const act = useInbox((s) => s.act)
  const projects = useHub((s) => s.projects)
  const setProject = useHub((s) => s.setProject)
  const Icon = ICON[item.kind] ?? BellIcon
  const unread = !item.read && item.state === "open"
  // The project goes along, for a link opened in a new tab.
  const href = item.project
    ? `${item.link}${item.link.includes("?") ? "&" : "?"}project=${encodeURIComponent(item.project)}`
    : item.link

  return (
    <li className="group flex items-start gap-1 border-b px-1 py-1 last:border-b-0">
      <Link
        to={href}
        data-item={item.id}
        onClick={(e) => {
          if (unread) void act([item.id], "read")
          if (e.metaKey || e.ctrlKey || e.shiftKey) return
          e.preventDefault()
          if (item.project && projects[item.project]) setProject(item.project)
          void navigate(item.link)
        }}
        className="flex min-w-0 flex-1 items-start gap-3 rounded-lg px-2 py-2 outline-hidden hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring"
      >
        <span
          className={cn(
            "mt-1.5 size-1.5 shrink-0 rounded-full",
            unread && "bg-primary"
          )}
        />
        <Icon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
        <span className="min-w-0 flex-1">
          <span
            className={cn("block text-sm break-words", unread && "font-medium")}
          >
            {unread && <span className="sr-only">Unread: </span>}
            {item.title}
          </span>
          {item.detail && (
            <span className="block text-xs break-words text-muted-foreground">
              {item.detail}
            </span>
          )}
          <span className="block text-xs text-muted-foreground">
            {item.project &&
              `${projects[item.project]?.name ?? item.project}, `}
            {item.state === "snoozed" && item.snoozed_until
              ? `back ${new Date(item.snoozed_until).toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" })}`
              : timeAgo(item.changed_at, now)}
            {item.closed_at && ", closed by itself"}
          </span>
        </span>
      </Link>
      <div className="flex shrink-0 items-center gap-1 py-1.5">
        {item.state === "open" ? (
          <>
            <Button
              size="icon-sm"
              variant="ghost"
              data-done
              aria-label="Done"
              title="Done (e)"
              onClick={() => void act([item.id], "done")}
            >
              <CheckIcon />
            </Button>
            <DropdownMenu>
              <DropdownMenuTrigger
                data-snooze
                aria-label="Snooze"
                title="Snooze (s)"
                render={<Button size="icon-sm" variant="ghost" />}
              >
                <ClockIcon />
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" className="min-w-40">
                {SNOOZE.map((s) => (
                  <DropdownMenuItem
                    key={s.label}
                    onClick={() => void act([item.id], "snooze", s.until())}
                  >
                    {s.label}
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
          </>
        ) : (
          !item.closed_at && (
            <Button
              size="icon-sm"
              variant="ghost"
              aria-label="Move back to open"
              title="Move back to open"
              onClick={() => void act([item.id], "reopen")}
            >
              <Undo2Icon />
            </Button>
          )
        )}
      </div>
    </li>
  )
}

/** j and k (or the arrows) move, Enter opens, e is done, s snoozes. */
function useKeys(list: React.RefObject<HTMLDivElement | null>) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const at = e.target as HTMLElement
      if (e.metaKey || e.ctrlKey || e.altKey || e.defaultPrevented) return
      if (at.closest("input, textarea, select, [role=menu], [role=dialog]"))
        return
      if (at.closest("[role=listbox], [role=combobox], [role=tablist]")) return
      const all = rows(list.current)
      const here = at.closest("li")?.querySelector<HTMLElement>("[data-item]")
      const n = here ? all.indexOf(here) : -1
      const go = (el?: HTMLElement) => {
        e.preventDefault()
        el?.focus()
        el?.scrollIntoView({ block: "nearest" })
      }
      if (e.key === "j" || e.key === "ArrowDown")
        go(all[Math.min(n + 1, all.length - 1)])
      else if (e.key === "k" || e.key === "ArrowUp") go(all[Math.max(n - 1, 0)])
      else if (e.key === "e" && n >= 0) {
        const next = all[n + 1] ?? all[n - 1]
        const done = here
          ?.closest("li")
          ?.querySelector<HTMLElement>("[data-done]")
        if (!done) return
        go(next)
        done.click()
      } else if (e.key === "s" && n >= 0) {
        e.preventDefault()
        here
          ?.closest("li")
          ?.querySelector<HTMLElement>("[data-snooze]")
          ?.click()
      }
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [list])
}

export function InboxPage() {
  const { items, failed, load, act } = useInbox()
  const projects = useHub((s) => s.projects)
  const requests = useSecretRequests().filter((r) => r.waiting)
  const [params, setParams] = useSearchParams()
  const [only, setOnly] = useState("all")
  const list = useRef<HTMLDivElement>(null)
  const now = useNow(30000)
  useKeys(list)

  const state = oneOf(params.get("state"), STATES, "open")
  const project = only !== "all" && projects[only] ? only : "all"
  const shown = (items ?? []).filter(
    (i) =>
      // A waiting approval is shown with its command and answers instead.
      !(i.kind === "secret_approval" && i.state === "open") &&
      (project === "all" || i.project === project)
  )
  const here = shown.filter((i) => i.state === state)
  const unread = shown.filter((i) => i.state === "open" && !i.read)
  const waiting = state === "open" ? requests : []
  const choices = [
    { value: "all", label: "All projects" },
    ...Object.values(projects).map((p) => ({ value: p.id, label: p.name })),
  ]

  return (
    <Page className="max-w-[960px]">
      <PageHeader
        title="Inbox"
        actions={
          <>
            {choices.length > 2 && (
              <Select
                items={choices}
                value={project}
                onValueChange={(v) => setOnly((v as string) ?? "all")}
              >
                <SelectTrigger size="sm" aria-label="Project">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {choices.map((c) => (
                    <SelectItem key={c.value} value={c.value}>
                      {c.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            )}
            <Button
              size="sm"
              variant="outline"
              disabled={unread.length === 0}
              onClick={() =>
                void act(
                  unread.map((i) => i.id),
                  "read"
                )
              }
            >
              Mark all read
            </Button>
            <DocsLink path="guide/inbox.md">Docs</DocsLink>
          </>
        }
      />
      <div className="flex flex-wrap items-center justify-between gap-3">
        <Tabs
          value={state}
          onValueChange={(v) =>
            setParams(v === "open" ? {} : { state: v as string }, {
              replace: true,
            })
          }
        >
          <TabsList>
            {STATES.map((s) => {
              const n = shown.filter((i) => i.state === s).length
              return (
                <TabsTrigger key={s} value={s}>
                  {LABEL[s]}
                  {s !== "done" && n > 0 && ` ${n}`}
                </TabsTrigger>
              )
            })}
          </TabsList>
        </Tabs>
        {here.length > 0 && (
          <div className="hidden items-center gap-1.5 text-xs text-muted-foreground md:flex">
            <Kbd>j</Kbd>
            <Kbd>k</Kbd> move <Kbd>↵</Kbd> open
            {state === "open" && (
              <>
                {" "}
                <Kbd>e</Kbd> done <Kbd>s</Kbd> snooze
              </>
            )}
          </div>
        )}
      </div>
      {waiting.length > 0 && (
        <section className="flex flex-col gap-2">
          <SectionTitle>Waiting for your answer</SectionTitle>
          <div className="overflow-hidden rounded-xl border">
            {waiting.map((r) => (
              <RequestRow key={r.id} request={r} />
            ))}
          </div>
        </section>
      )}
      <div ref={list} className="flex flex-col gap-6">
        {state === "done"
          ? here.length > 0 && (
              <ul className="rounded-xl border bg-card">
                {here
                  .toSorted(
                    (a, b) =>
                      (b.done_at ?? b.closed_at ?? 0) -
                      (a.done_at ?? a.closed_at ?? 0)
                  )
                  .map((i) => (
                    <Row key={i.id} item={i} now={now} />
                  ))}
              </ul>
            )
          : GROUPS.map((g) => {
              const some = here.filter((i) => i.priority === g.priority)
              if (some.length === 0) return null
              return (
                <section key={g.priority} className="flex flex-col gap-2">
                  <SectionTitle>
                    <span className={g.tone}>{g.label}</span>
                  </SectionTitle>
                  <ul className="rounded-xl border bg-card">
                    {some.map((i) => (
                      <Row key={i.id} item={i} now={now} />
                    ))}
                  </ul>
                </section>
              )
            })}
      </div>
      {here.length === 0 && waiting.length === 0 && (
        <Empty
          state={state}
          loading={!items && !failed}
          failed={failed && !items}
          retry={() => void load()}
        />
      )}
    </Page>
  )
}

function Empty({
  state,
  loading,
  failed,
  retry,
}: {
  state: InboxState
  loading: boolean
  failed: boolean
  retry: () => void
}) {
  if (loading) return null
  if (failed)
    return (
      <EmptyState icon={InboxIcon} title="Couldn't load the inbox">
        <Button size="sm" variant="outline" onClick={retry}>
          Try again
        </Button>
      </EmptyState>
    )
  if (state !== "open")
    return (
      <EmptyState
        icon={InboxIcon}
        title={state === "done" ? "Nothing done yet" : "Nothing snoozed"}
      />
    )
  return (
    <EmptyState icon={InboxIcon} title="Nothing needs you">
      Failed CI, reviews, conflicts, agents waiting for an answer and problems
      with your machines show up here, and leave by themselves once solved.
    </EmptyState>
  )
}
