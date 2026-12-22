import { useEffect, useMemo, useRef, useState } from "react"
import { Link, useSearchParams } from "react-router"
import {
  BotIcon,
  CircleDotIcon,
  DatabaseZapIcon,
  GitPullRequestIcon,
  HandIcon,
  LockIcon,
  MessageSquareIcon,
  PlusIcon,
  SendIcon,
  SplitIcon,
  UserPlusIcon,
  UsersIcon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { currentProjectId, useHub } from "@/api/store"
import type {
  TeamActor,
  TeamLease,
  TeamMessage,
  TeamSource,
  TeamOverview,
  TeamTask,
  TeamWork,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import { CopyBlock } from "@/components/app/copy"
import { LoadError } from "@/components/app/load-error"
import {
  DocsLink,
  EmptyState,
  Mono,
  Page,
  PageHeader,
  SectionTitle,
  Stat,
} from "@/components/app/page"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Switch } from "@/components/ui/switch"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Textarea } from "@/components/ui/textarea"
import { timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"
import { oneOf } from "@/lib/params"
import { docsUrl } from "@/nav"
import { errorText, showError } from "@/lib/errors"
import { Pressable } from "@/components/ui/pressable"

const TABS = ["people", "board", "messages", "cache"] as const

const mb = (b: number) =>
  b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${(b / 1e6).toFixed(1)} MB`

function useTeam() {
  const v = useHub((s) => s.teamVersion)
  const projectId = useHub(currentProjectId)
  const team = useApi(() => api.team(), [v])
  const board = useApi(() => api.teamBoard(), [v, projectId])
  const msgs = useApi(() => api.teamMessages(), [v, projectId])
  return { team, board, msgs }
}

export function TeamPage() {
  const [params, setParams] = useSearchParams()
  const tab = oneOf(params.get("tab"), TABS, "people")
  const { team, board, msgs } = useTeam()
  const [inviting, setInviting] = useState(false)
  const t = team.data
  const hasPeers = (t?.peers.length ?? 0) > 0
  const openTasks =
    board.data?.tasks.filter((x) => x.status !== "done").length ?? 0

  return (
    <Page>
      <PageHeader
        title="Team"
        actions={
          <>
            <DocsLink path="guide/team.md">How teams work</DocsLink>
            {hasPeers && (
              <Button
                variant="outline"
                size="sm"
                onClick={() => setInviting((x) => !x)}
              >
                <UserPlusIcon /> Invite
              </Button>
            )}
          </>
        }
      />
      {team.error && !t && (
        <EmptyState icon={UsersIcon} title="Couldn't load the team">
          {team.error}
        </EmptyState>
      )}
      {t && (!hasPeers || inviting) && <Setup t={t} first={!hasPeers} />}
      {t && hasPeers && (
        <Tabs
          value={tab}
          onValueChange={(v) =>
            setParams((p) => {
              p.set("tab", String(v))
              return p
            })
          }
        >
          <TabsList>
            <TabsTrigger value="people">
              People <Count n={t.peers.length + 1} />
            </TabsTrigger>
            <TabsTrigger value="board">
              Board <Count n={openTasks} />
            </TabsTrigger>
            <TabsTrigger value="messages">
              Messages <Count n={msgs.data?.unread ?? 0} tone="warn" hideZero />
            </TabsTrigger>
            <TabsTrigger value="cache">Cache</TabsTrigger>
          </TabsList>
        </Tabs>
      )}
      {t && hasPeers && tab === "people" && (
        <People t={t} reload={team.reload} />
      )}
      {t && hasPeers && tab === "board" && board.error && !board.data && (
        <LoadError
          what="the board"
          error={board.error}
          onRetry={board.reload}
        />
      )}
      {t && hasPeers && tab === "messages" && msgs.error && !msgs.data && (
        <LoadError
          what="the messages"
          error={msgs.error}
          onRetry={msgs.reload}
        />
      )}
      {t && hasPeers && tab === "board" && (board.data || !board.error) && (
        <Board
          tasks={board.data?.tasks ?? []}
          leases={board.data?.leases ?? []}
          reload={board.reload}
        />
      )}
      {t && hasPeers && tab === "messages" && (msgs.data || !msgs.error) && (
        <Messages
          t={t}
          msgs={msgs.data?.messages ?? []}
          next={msgs.data?.next ?? 0}
          unread={msgs.data?.unread ?? 0}
          reload={msgs.reload}
        />
      )}
      {t && hasPeers && tab === "cache" && <Cache t={t} />}
    </Page>
  )
}

function Count({
  n,
  tone,
  hideZero,
}: {
  n: number
  tone?: "warn"
  hideZero?: boolean
}) {
  if (hideZero && !n) return null
  return (
    <span
      className={cn(
        "ml-1 font-mono text-[11px] text-muted-foreground tabular-nums",
        tone === "warn" && n > 0 && "font-semibold text-warning"
      )}
    >
      {n}
    </span>
  )
}

// ---------- setup ----------

function Setup({ t, first }: { t: TeamOverview; first: boolean }) {
  const [invite, setInvite] = useState<string | null>(null)
  const [code, setCode] = useState("")
  const [busy, setBusy] = useState(false)
  const make = async () => {
    try {
      setInvite((await api.teamInvite()).invite)
    } catch (e) {
      toast.error(errorText(e))
    }
  }
  const join = async () => {
    setBusy(true)
    try {
      const r = await api.teamJoin(code.trim())
      toast.success(`Joined ${r.joined}'s team`)
      setCode("")
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="grid gap-4 lg:grid-cols-2">
      {first && (
        <div className="flex flex-col gap-2 lg:col-span-2">
          <div className="text-[15px] font-medium">Work with teammates</div>
          <p className="max-w-3xl text-sm text-muted-foreground">
            Each person runs their own hub. Paired hubs see each other's
            in-flight work and agents, share a task board and messages, and
            serve each other's caches. Code never leaves your machine; only
            branch names, PRs, agents and changed paths are shared.
          </p>
        </div>
      )}
      <div className="flex flex-col gap-3 rounded-xl border bg-card p-4">
        <div className="font-medium">Invite a teammate</div>
        {t.me.url ? (
          <>
            <div className="text-sm text-muted-foreground">
              Teammates reach your hub at <Mono>{t.me.url}</Mono>.
            </div>
            {invite ? (
              <CopyBlock
                label="They run this (valid once, for 24 hours)"
                text={`gm team join '${invite}'`}
              />
            ) : (
              <Button size="sm" className="self-start" onClick={make}>
                <UserPlusIcon /> Create invite
              </Button>
            )}
          </>
        ) : (
          <div className="text-sm text-muted-foreground">
            Teammates can't reach this hub yet. Restart it with{" "}
            <Mono>--team-listen &lt;address:port&gt;</Mono>, for example your
            Tailscale address. Only signed team requests are served there.
          </div>
        )}
      </div>
      <div className="flex flex-col gap-3 rounded-xl border bg-card p-4">
        <div className="font-medium">Join with an invite</div>
        <div className="flex gap-2">
          <Input
            value={code}
            onChange={(e) => setCode(e.target.value)}
            placeholder="gittem-invite:http://…"
            className="font-mono text-xs"
          />
          <Button
            size="sm"
            disabled={!code.trim().startsWith("gittem-invite:") || busy}
            onClick={join}
          >
            Join
          </Button>
        </div>
        <div className="text-xs text-muted-foreground">
          You are <b className="font-medium text-foreground">{t.me.user}</b>{" "}
          (key <Mono>{t.me.short}</Mono>). Teammates see this name.
        </div>
      </div>
    </div>
  )
}

// ---------- people ----------

function RemovePeer({
  peer,
  onRemoved,
}: {
  peer: TeamOverview["peers"][number]
  onRemoved: () => void
}) {
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState(false)
  const remove = async () => {
    setBusy(true)
    try {
      await api.teamRemove(peer.id)
      setOpen(false)
      toast.success(`Removed ${peer.user}`)
      onRemoved()
    } catch (e) {
      showError(`Couldn't remove ${peer.user}`, e)
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <Button
        size="xs"
        variant="ghost"
        className="ml-auto"
        onClick={() => setOpen(true)}
      >
        Remove
      </Button>
      <Dialog open={open} onOpenChange={(o) => !busy && setOpen(o)}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Remove {peer.user}?</DialogTitle>
          </DialogHeader>
          <p className="text-sm text-muted-foreground">
            This hub unpairs from <Mono>{peer.hub_name}</Mono>. They keep yours
            in their list until they remove it there, and your other teammates'
            hubs keep theirs. Pairing again takes a new invite.
          </p>
          <DialogFooter>
            <Button
              variant="outline"
              disabled={busy}
              onClick={() => setOpen(false)}
            >
              Cancel
            </Button>
            <Button
              variant="destructive"
              disabled={busy}
              onClick={() => void remove()}
            >
              Remove
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  )
}

function People({ t, reload }: { t: TeamOverview; reload: () => void }) {
  const now = useNow(5000)
  const [share, setShare] = useState(t.settings.share_paths)
  const people = [
    {
      key: "me",
      user: `${t.me.user} (you)`,
      hub: t.me.hub_name,
      online: true,
      error: null as string | null,
      work: t.me.work,
      peer: null as TeamOverview["peers"][number] | null,
    },
    ...t.peers.map((p) => ({
      key: p.id,
      user: p.user,
      hub: p.hub_name,
      online: p.online,
      error: p.error,
      work: p.work,
      peer: p,
    })),
  ]
  return (
    <div className="flex flex-col gap-4">
      <div className="grid gap-4 xl:grid-cols-2">
        {people.map((p) => (
          <div
            key={p.key}
            className="flex min-w-0 flex-col gap-3 rounded-xl border bg-card p-4"
          >
            <div className="flex items-center gap-2">
              <span
                className={cn(
                  "size-2 shrink-0 rounded-full",
                  p.online ? "bg-success" : "bg-muted-foreground/40"
                )}
                title={p.online ? "Online" : (p.error ?? "Offline")}
              />
              <span className="font-medium">{p.user}</span>
              <span className="truncate text-xs text-muted-foreground">
                {p.hub}
              </span>
              <span className="ml-auto text-xs text-muted-foreground">
                {p.work.length} in flight
              </span>
            </div>
            {p.error && !p.online && (
              <div className="truncate text-xs text-muted-foreground">
                Can't reach their hub: {p.error}
              </div>
            )}
            <WorkList work={p.work} now={now} />
            {p.peer && (
              <div className="flex items-center gap-2 border-t pt-3 text-xs text-muted-foreground">
                <label className="flex items-center gap-2">
                  <Switch
                    size="sm"
                    checked={p.peer.trust_builds}
                    onCheckedChange={async (v) => {
                      if (!p.peer) return
                      try {
                        await api.teamTrust(p.peer.id, v)
                      } catch (e) {
                        showError("Couldn't change the setting", e)
                      }
                    }}
                  />
                  Use build outputs {p.peer.user} caches
                </label>
                <RemovePeer peer={p.peer} onRemoved={reload} />
              </div>
            )}
          </div>
        ))}
      </div>
      <label className="flex items-center gap-2 text-xs text-muted-foreground">
        <Switch
          size="sm"
          checked={share}
          onCheckedChange={async (v) => {
            setShare(v)
            try {
              await api.teamSettings({ ...t.settings, share_paths: v })
            } catch (e) {
              setShare(!v)
              showError("Couldn't change the setting", e)
            }
          }}
        />
        Share the paths my in-flight work changes (teammates' agents get
        conflict warnings; file contents are never shared)
      </label>
    </div>
  )
}

function WorkList({ work, now }: { work: TeamWork[]; now: number }) {
  const [open, setOpen] = useState<string | null>(null)
  if (!work.length)
    return (
      <div className="text-sm text-muted-foreground">Nothing in flight.</div>
    )
  return (
    <div className="flex flex-col divide-y rounded-lg border">
      {work.slice(0, 12).map((w) => {
        const k = `${w.repo}:${w.branch}`
        return (
          <div key={k} className="flex flex-col gap-1 px-3 py-2 text-[13px]">
            <Pressable
              className="flex min-w-0 items-center gap-2 text-left"
              aria-expanded={open === k}
              onClick={() => setOpen(open === k ? null : k)}
            >
              {w.pr ? (
                <GitPullRequestIcon className="size-3.5 shrink-0 text-muted-foreground" />
              ) : (
                <SplitIcon className="size-3.5 shrink-0 text-muted-foreground" />
              )}
              <span className="min-w-0 truncate">
                {w.branch ?? "detached"}
                {w.pr && (
                  <span className="text-muted-foreground"> #{w.pr}</span>
                )}
              </span>
              {w.agent && (
                <Badge
                  variant="secondary"
                  className="shrink-0 gap-1 text-[10px]"
                >
                  <BotIcon className="size-3" />
                  {w.agent}
                </Badge>
              )}
              {w.active && (
                <span
                  className="size-1.5 shrink-0 rounded-full bg-success"
                  title="Being edited right now"
                />
              )}
              <span className="ml-auto shrink-0 text-xs text-muted-foreground tabular-nums">
                {w.changed} changed
                {w.last_activity ? ` · ${timeAgo(w.last_activity, now)}` : ""}
              </span>
            </Pressable>
            {open === k && w.paths.length > 0 && (
              <div className="flex flex-col gap-0.5 pl-5 font-mono text-[11.5px] text-muted-foreground">
                {w.paths.slice(0, 30).map((p) => (
                  <span key={p} className="truncate">
                    {p}
                  </span>
                ))}
                {w.paths.length > 30 && (
                  <span>+{w.paths.length - 30} more</span>
                )}
              </div>
            )}
          </div>
        )
      })}
      {work.length > 12 && (
        <div className="px-3 py-1.5 text-xs text-muted-foreground">
          +{work.length - 12} more
        </div>
      )}
    </div>
  )
}

// ---------- board ----------

function who(a: TeamActor | null) {
  if (!a) return ""
  return `${a.user}${a.agent ? ` (${a.agent})` : ""}`
}

const COLUMNS: { status: TeamTask["status"]; label: string }[] = [
  { status: "open", label: "Open" },
  { status: "doing", label: "Doing" },
  { status: "blocked", label: "Blocked" },
  { status: "done", label: "Done" },
]

function Board({
  tasks,
  leases,
  reload,
}: {
  tasks: TeamTask[]
  leases: TeamLease[]
  reload: () => void
}) {
  const now = useNow(10_000)
  const [title, setTitle] = useState("")
  const [paths, setPaths] = useState("")
  const add = async () => {
    try {
      await api.teamPost({
        kind: "task",
        title: title.trim(),
        text: title.trim(),
        paths: paths
          .split(",")
          .map((x) => x.trim())
          .filter(Boolean),
      })
      setTitle("")
      setPaths("")
      reload()
    } catch (e) {
      showError("Couldn't add the task", e)
    }
  }
  const act = async (body: Parameters<typeof api.teamPost>[0]) => {
    try {
      await api.teamPost(body)
      reload()
    } catch (e) {
      toast.error(errorText(e))
    }
  }
  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-wrap gap-2">
        <Input
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          placeholder="New task for the team…"
          className="min-w-64 flex-1"
          onKeyDown={(e) => e.key === "Enter" && title.trim() && add()}
        />
        <Input
          value={paths}
          onChange={(e) => setPaths(e.target.value)}
          placeholder="Paths it touches (optional, comma-separated)"
          className="w-80 font-mono text-xs"
        />
        <Button size="sm" disabled={!title.trim()} onClick={add}>
          <PlusIcon /> Add
        </Button>
      </div>
      <div className="grid gap-4 lg:grid-cols-4">
        {COLUMNS.map((c) => {
          const col = tasks
            .filter((x) => x.status === c.status)
            .sort((a, b) => b.updated_at - a.updated_at)
          return (
            <div key={c.status} className="flex min-w-0 flex-col gap-2">
              <div className="flex items-center gap-2 px-1 text-xs font-medium text-muted-foreground">
                {c.label}
                <span className="font-mono">{col.length}</span>
              </div>
              {col.slice(0, c.status === "done" ? 8 : 50).map((x) => (
                <div
                  key={x.id}
                  className={cn(
                    "flex flex-col gap-2 rounded-lg border bg-card p-3 text-[13px]",
                    x.mine && "border-primary/40"
                  )}
                >
                  <div className="font-medium">{x.title}</div>
                  {x.text && x.text !== x.title && (
                    <div className="line-clamp-3 text-xs text-muted-foreground">
                      {x.text}
                    </div>
                  )}
                  {x.paths.length > 0 && (
                    <div className="truncate font-mono text-[11px] text-muted-foreground">
                      {x.paths.join(", ")}
                    </div>
                  )}
                  <div className="text-xs text-muted-foreground">
                    {x.claimed_by ? (
                      <>
                        <HandIcon className="mr-1 inline size-3" />
                        {who(x.claimed_by)}
                        {x.claimed_by.branch && (
                          <>
                            {" "}
                            on <Mono>{x.claimed_by.branch}</Mono>
                          </>
                        )}
                      </>
                    ) : (
                      <>
                        by {x.by_user} · {timeAgo(x.at, now)}{" "}
                        <SourceTag s={x.source} />
                      </>
                    )}
                  </div>
                  {x.lost_claims.length > 0 && (
                    <div className="text-[11px] text-muted-foreground">
                      Also claimed, later:{" "}
                      {x.lost_claims.map((a) => who(a)).join(", ")}
                    </div>
                  )}
                  <div className="flex flex-wrap gap-1.5">
                    {x.status === "open" && (
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={() => act({ kind: "claim", re: x.id })}
                      >
                        Claim
                      </Button>
                    )}
                    {x.mine &&
                      (["doing", "blocked", "done", "open"] as const)
                        .filter((s) => s !== x.status)
                        .map((s) => (
                          <Button
                            key={s}
                            size="xs"
                            variant="ghost"
                            onClick={() =>
                              act({ kind: "update", re: x.id, status: s })
                            }
                          >
                            {s === "open" ? "Release" : s}
                          </Button>
                        ))}
                  </div>
                </div>
              ))}
              {col.length === 0 && (
                <div className="rounded-lg border border-dashed p-3 text-center text-xs text-muted-foreground">
                  None
                </div>
              )}
            </div>
          )
        })}
      </div>
      <SectionTitle>Path leases</SectionTitle>
      {leases.length === 0 ? (
        <div className="text-sm text-muted-foreground">
          No one has announced edits. Agents call <Mono>lease_paths</Mono>{" "}
          before changing shared code; teammates' agents see it in{" "}
          <Mono>conflicts</Mono>.
        </div>
      ) : (
        <div className="flex flex-col divide-y rounded-xl border bg-card">
          {leases.map((l) => (
            <div
              key={l.id}
              className="flex items-center gap-3 px-4 py-2 text-[13px]"
            >
              <LockIcon className="size-3.5 shrink-0 text-muted-foreground" />
              <Mono className="min-w-0 truncate">{l.paths.join(", ")}</Mono>
              <span className="truncate text-muted-foreground">
                {who(l.by)}
                {l.text ? ` · ${l.text}` : ""}
              </span>
              <SourceTag s={l.source} />
              <span className="ml-auto shrink-0 text-xs text-muted-foreground">
                until {new Date(l.expires_at).toLocaleTimeString()}
              </span>
              {l.mine && (
                <Button
                  size="xs"
                  variant="ghost"
                  onClick={() => act({ kind: "release", re: l.id })}
                >
                  Release
                </Button>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

// ---------- messages ----------

function Messages({
  t,
  msgs,
  next,
  unread,
  reload,
}: {
  t: TeamOverview
  msgs: TeamMessage[]
  next: number
  unread: number
  reload: () => void
}) {
  const now = useNow(10_000)
  const [text, setText] = useState("")
  const [to, setTo] = useState("all")
  const end = useRef<HTMLDivElement>(null)
  useEffect(() => {
    end.current?.scrollIntoView({ block: "end" })
  }, [msgs.length])
  // Seen here = read. Best effort: if it fails, the messages stay unread until seen again.
  useEffect(() => {
    if (unread > 0) api.teamRead(next).catch(() => undefined)
  }, [unread, next])
  const targets = useMemo(
    () => [
      { v: "all", label: "Everyone" },
      ...t.peers.map((p) => ({ v: `user:${p.user}`, label: p.user })),
      ...t.peers.flatMap((p) =>
        p.work
          .filter((w) => w.agent && w.branch)
          .slice(0, 6)
          .map((w) => ({
            v: `branch:${w.branch}`,
            label: `${p.user}'s ${w.agent} on ${w.branch}`,
          }))
      ),
    ],
    [t.peers]
  )
  const send = async () => {
    try {
      await api.teamPost({ kind: "msg", to, text: text.trim() })
      setText("")
      reload()
    } catch (e) {
      toast.error(errorText(e))
    }
  }
  return (
    <div className="flex flex-col gap-4">
      <div className="flex max-h-[560px] flex-col gap-1 overflow-auto rounded-xl border bg-card p-2">
        {msgs.length === 0 && (
          <EmptyState icon={MessageSquareIcon} title="No messages yet">
            People and agents write here; agents use the{" "}
            <Mono>send_message</Mono> and <Mono>inbox</Mono> tools.
          </EmptyState>
        )}
        {msgs.map((m) => (
          <div
            key={m.id}
            className={cn(
              "flex flex-col gap-0.5 rounded-lg px-3 py-2",
              m.unread && "bg-warning/10",
              m.mine && "bg-muted/40"
            )}
          >
            <div className="flex flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
              <span className="font-medium text-foreground">{m.user}</span>
              {m.from.agent && (
                <span className="inline-flex items-center gap-1">
                  <BotIcon className="size-3" />
                  {m.from.agent}
                </span>
              )}
              {m.from.branch && <Mono>{m.from.branch}</Mono>}
              <SourceTag s={m.source} />
              <span>→ {toLabel(m.to)}</span>
              <span className="ml-auto">{timeAgo(m.at, now)}</span>
            </div>
            <div className="text-[13.5px] whitespace-pre-wrap">{m.text}</div>
          </div>
        ))}
        <div ref={end} />
      </div>
      <div className="flex flex-col gap-2">
        <div className="flex flex-wrap gap-1.5">
          {targets.map((x) => (
            <Pressable
              key={x.v}
              aria-pressed={to === x.v}
              onClick={() => setTo(x.v)}
              className={cn(
                "rounded-md border px-2 py-1 text-xs",
                to === x.v
                  ? "border-foreground/30 bg-muted font-medium"
                  : "text-muted-foreground hover:bg-muted/50"
              )}
            >
              {x.label}
            </Pressable>
          ))}
        </div>
        <div className="flex gap-2">
          <Textarea
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder="Write to your team and their agents…"
            className="min-h-16"
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && text.trim())
                void send()
            }}
          />
          <Button className="self-end" disabled={!text.trim()} onClick={send}>
            <SendIcon /> Send
          </Button>
        </div>
      </div>
    </div>
  )
}

function toLabel(to: string | null) {
  if (!to || to === "all") return "everyone"
  if (to.startsWith("user:")) return to.slice(5)
  if (to.startsWith("branch:")) return to.slice(7)
  return to
}

// ---------- cache ----------

function Cache({ t }: { t: TeamOverview }) {
  const c = t.cache
  const lookups = c.local_hits + c.peer_hits + c.misses
  return (
    <div className="flex flex-col gap-5">
      <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
        <Stat
          label="Hits from your cache"
          value={c.local_hits}
          icon={DatabaseZapIcon}
          hint={lookups ? `${c.misses} misses` : "No lookups yet"}
        />
        <Stat
          label="Hits from teammates"
          value={c.peer_hits}
          icon={UsersIcon}
          hint={`${mb(c.bytes_from_peers)} fetched instead of rebuilt`}
        />
        <Stat
          label="Stored here"
          value={c.entries}
          icon={CircleDotIcon}
          hint={mb(c.bytes)}
        />
        <Stat
          label="Refused"
          value={c.refused}
          icon={LockIcon}
          hint="Untrusted signer or bad hash"
          tone={c.refused ? "warning" : "default"}
        />
      </div>
      {c.by_peer.length > 0 && (
        <>
          <SectionTitle>From teammates</SectionTitle>
          <div className="flex flex-col divide-y rounded-xl border bg-card">
            {c.by_peer.map((p) => (
              <div
                key={p.user}
                className="flex items-center gap-3 px-4 py-2 text-[13px]"
              >
                <span className="font-medium">{p.user}</span>
                <span className="ml-auto text-muted-foreground tabular-nums">
                  {p.hits} hits · {mb(p.bytes)}
                </span>
              </div>
            ))}
          </div>
        </>
      )}
      {c.parse_packs.length > 0 && (
        <>
          <SectionTitle>Code index</SectionTitle>
          <div className="flex flex-col divide-y rounded-xl border bg-card">
            {c.parse_packs.map((p) => (
              <div
                key={p.repo + p.at}
                className="flex items-center gap-3 px-4 py-2 text-[13px]"
              >
                <Mono>{p.repo}</Mono>
                <span className="text-muted-foreground">
                  {p.parses.toLocaleString()} parsed files from {p.from} in{" "}
                  {p.ms} ms ({mb(p.bytes)})
                </span>
              </div>
            ))}
          </div>
        </>
      )}
      <div className="text-sm text-muted-foreground">
        Wrap any build step with <Mono>gm cache run</Mono>, or point ccache,
        sccache or Bazel at this hub. See{" "}
        <Link
          className="underline underline-offset-2"
          to="#"
          onClick={(e) => {
            e.preventDefault()
            window.open(docsUrl("guide/team.md#shared-cache"), "_blank")
          }}
        >
          the guide
        </Link>
        .
      </div>
    </div>
  )
}

/** Where something came from, said only when it isn't a teammate's hub elsewhere or this one. */
function SourceTag({ s }: { s?: TeamSource }) {
  if (!s || s.kind === "team" || s.kind === "me") return null
  const at = s.hub_name || s.hub
  const label =
    s.kind === "local"
      ? "hub on this machine"
      : s.kind === "demo"
        ? "demo hub"
        : "unknown hub"
  const title =
    s.kind === "local"
      ? `From a hub on this machine${at ? ` (${at})` : ""}: a test or a demo, not a colleague`
      : s.kind === "demo"
        ? `From a demo hub${at ? ` (${at})` : ""}: made up, not a colleague`
        : "From a hub this one doesn't know"
  return (
    <Badge variant="outline" className="text-warning" title={title}>
      {label}
    </Badge>
  )
}
