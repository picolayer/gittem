import { useEffect, useState } from "react"
import {
  BotIcon,
  CheckIcon,
  CopyIcon,
  Loader2Icon,
  SendIcon,
  SquareIcon,
} from "lucide-react"

import { api, withSignal } from "@/api/client"
import { useHub } from "@/api/store"
import type {
  AgentMode,
  AgentRun,
  JobLogLine,
  WorktreeAgents,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import { LogView } from "@/components/app/log-view"
import { Mono } from "@/components/app/page"
import { StatusDot } from "@/components/app/status"
import { Button } from "@/components/ui/button"
import { Label } from "@/components/ui/label"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { Textarea } from "@/components/ui/textarea"
import { useCopy } from "@/lib/copy"
import { showError } from "@/lib/errors"
import { timeAgo } from "@/lib/format"

const MODES: Record<AgentMode, string> = {
  edit: "May edit files",
  auto: "May edit and run commands",
  plan: "Only reads and plans",
}

export const agentWorking = (r?: AgentRun) =>
  !!r && ["starting", "running", "stopping"].includes(r.state)

/** Agents this machine has, and the last run in each worktree. */
export function useWorktreeAgents() {
  const version = useHub((s) => s.localServicesVersion)
  return useApi(() => api.worktreeAgents(), [version])
}

export interface AgentTask {
  task: string
  agent: string
  mode: AgentMode
}

/** What to do, which agent does it, and what it may do on its own. */
export function AgentTaskFields({
  agents,
  value,
  onChange,
  label,
}: {
  agents: WorktreeAgents["agents"]
  value: AgentTask
  onChange: (v: AgentTask) => void
  label: string
}) {
  const agent = agents.find((a) => a.id === value.agent) ?? agents[0]
  const mode = agent.modes.includes(value.mode) ? value.mode : agent.modes[0]
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor="agent-task">{label}</Label>
      <Textarea
        id="agent-task"
        value={value.task}
        rows={3}
        onChange={(e) =>
          onChange({ task: e.target.value, agent: agent.id, mode })
        }
        placeholder="Fix the retry in the payment job, with a test"
      />
      <div className="flex flex-wrap gap-2">
        <Select
          items={agents.map((a) => ({ value: a.id, label: a.name }))}
          value={agent.id}
          onValueChange={(v) => onChange({ ...value, agent: v as string })}
        >
          <SelectTrigger size="sm" aria-label="Agent">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {agents.map((a) => (
              <SelectItem key={a.id} value={a.id}>
                {a.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select
          items={agent.modes.map((m) => ({ value: m, label: MODES[m] }))}
          value={mode}
          onValueChange={(v) => onChange({ ...value, mode: v as AgentMode })}
        >
          <SelectTrigger size="sm" aria-label="What it may do">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {agent.modes.map((m) => (
              <SelectItem key={m} value={m}>
                {MODES[m]}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
    </div>
  )
}

const EMPTY: AgentTask = { task: "", agent: "", mode: "edit" }

/** The task as the hub takes it: the agent and mode shown when none was picked. */
export function startAgent(
  path: string,
  agents: WorktreeAgents["agents"],
  t: AgentTask,
  go_on = false
) {
  const agent = agents.find((a) => a.id === t.agent) ?? agents[0]
  const mode = agent.modes.includes(t.mode) ? t.mode : agent.modes[0]
  return api.startWorktreeAgent({
    path,
    agent: agent.id,
    mode,
    task: t.task.trim(),
    continue: go_on,
  })
}

/** The agent in one worktree: start it, follow what it does, stop it, tell it more. */
export function WorktreeAgent({
  path,
  data,
  reload,
  now,
}: {
  path: string
  data: WorktreeAgents
  reload: () => void
  now: number
}) {
  const run = data.runs.find((r) => r.path === path)
  const [form, setForm] = useState<AgentTask>(EMPTY)
  const [asking, setAsking] = useState(false)
  const [busy, setBusy] = useState(false)
  const { copied, copy } = useCopy()
  const working = agentWorking(run)
  const goOn = !!run?.resume && data.agents.some((a) => a.id === run.agent)

  const act = async (what: string, f: () => Promise<unknown>) => {
    setBusy(true)
    try {
      await f()
      setForm(EMPTY)
      setAsking(false)
      reload()
    } catch (e) {
      showError(what, e)
    } finally {
      setBusy(false)
    }
  }

  if (!run && data.agents.length === 0) return null
  const name = (id: string) => data.agents.find((a) => a.id === id)?.name ?? id
  return (
    <div data-slot="worktree-agent" className="flex flex-col gap-2">
      {run && (
        <>
          <div className="flex flex-wrap items-center gap-2">
            <StatusDot
              label={null}
              tone={
                working
                  ? "success"
                  : run.state === "failed"
                    ? "destructive"
                    : "muted"
              }
              pulse={working}
            />
            <span className="font-medium">{name(run.agent)}</span>
            <span className="text-muted-foreground">
              {working
                ? `working, started ${timeAgo(run.started_at, now)}`
                : run.state === "failed"
                  ? `failed${run.exit_code == null ? "" : ` (exit ${run.exit_code})`}`
                  : run.state === "exited"
                    ? "finished"
                    : "stopped"}
              {" · "}
              {MODES[run.mode].toLowerCase()}
            </span>
            {working && (
              <Button
                size="xs"
                variant="outline"
                disabled={busy}
                onClick={() =>
                  act("Couldn't stop the agent", () =>
                    api.stopWorktreeAgent(path)
                  )
                }
              >
                <SquareIcon /> Stop
              </Button>
            )}
          </div>
          <p className="line-clamp-3 whitespace-pre-wrap">{run.task}</p>
          <div className="h-72 [&>div]:min-h-0">
            <AgentLog key={path} path={path} running={working} />
          </div>
          {run.resume && !working && (
            <div className="flex min-w-0 items-center gap-1 text-muted-foreground">
              <span className="shrink-0">Take over in a terminal:</span>
              <Mono className="truncate">{run.resume}</Mono>
              <Button
                size="icon-sm"
                variant="ghost"
                aria-label="Copy the command"
                onClick={() =>
                  void copy(
                    `cd '${path.replaceAll("'", "'\\''")}' && ${run.resume}`
                  )
                }
              >
                {copied ? <CheckIcon className="text-success" /> : <CopyIcon />}
              </Button>
            </div>
          )}
        </>
      )}
      {!working && data.agents.length > 0 && (asking || goOn) && (
        <form
          className="flex max-w-xl flex-col gap-2"
          onSubmit={(e) => {
            e.preventDefault()
            if (busy || !form.task.trim()) return
            const more = goOn && !asking
            void act("Couldn't start the agent", () =>
              startAgent(
                path,
                data.agents,
                more ? { ...form, agent: run.agent } : form,
                more
              )
            )
          }}
        >
          <AgentTaskFields
            agents={
              goOn && !asking
                ? data.agents.filter((a) => a.id === run.agent)
                : data.agents
            }
            value={form}
            onChange={setForm}
            label={goOn && !asking ? "Tell it more" : "Task"}
          />
          <div className="flex gap-2">
            <Button
              size="sm"
              type="submit"
              disabled={busy || !form.task.trim()}
            >
              {busy ? <Loader2Icon className="animate-spin" /> : <SendIcon />}
              {goOn && !asking ? "Send" : "Start"}
            </Button>
            {asking && (
              <Button
                size="sm"
                type="button"
                variant="ghost"
                onClick={() => setAsking(false)}
              >
                Cancel
              </Button>
            )}
          </div>
        </form>
      )}
      {!working && !asking && data.agents.length > 0 && (
        <Button
          size="sm"
          variant="outline"
          className="self-start"
          onClick={() => setAsking(true)}
        >
          <BotIcon /> {run ? "Start a new session" : "Start an agent"}
        </Button>
      )}
    </div>
  )
}

/** Follows what the agent says with long polls while it is on screen. */
function AgentLog({ path, running }: { path: string; running: boolean }) {
  const [lines, setLines] = useState<JobLogLine[]>([])
  useEffect(() => {
    const abort = new AbortController()
    const { signal } = abort
    let since = 0
    const loop = async () => {
      while (!signal.aborted) {
        try {
          const r = await withSignal(signal, () =>
            api.worktreeAgentLogs(path, since, since ? 25 : 0)
          )
          if (signal.aborted) return
          if (r.lines.length) {
            const add = r.lines.map((l) => ({ ...l, ts: l.at }))
            setLines((prev) => [...prev, ...add].slice(-3000))
          }
          since = Math.max(since, r.seq)
          if (!since) await new Promise((res) => setTimeout(res, 1000))
        } catch {
          if (signal.aborted) return
          await new Promise((res) => setTimeout(res, 2000))
        }
      }
    }
    void loop()
    return () => abort.abort()
  }, [path])
  return <LogView lines={lines} running={running} />
}
