import { memo, useEffect, useMemo, useRef, useState } from "react"
import {
  Link,
  useLocation,
  useNavigate,
  useParams,
  useSearchParams,
} from "react-router"
import {
  BanIcon,
  CornerDownLeftIcon,
  DatabaseZapIcon,
  FlaskConicalIcon,
  FolderGit2Icon,
  FolderSyncIcon,
  HistoryIcon,
  PlayIcon,
  SparklesIcon,
  TargetIcon,
  TerminalSquareIcon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { currentProjectId, sortJobs, sortNodes, useHub } from "@/api/store"
import type { Job, JobLogLine, PipelineRun } from "@/api/types"
import {
  ciHealth,
  CiRunDetail,
  CiRunRow,
  ms,
  runState,
  useCiRuns,
} from "@/components/app/ci"
import { GithubIcon } from "@/components/app/brand-icons"
import { EmptyState, Mono, Page, PageHeader } from "@/components/app/page"
import { PreviewBadge, PreviewOnly, SoonButton } from "@/components/app/preview"
import {
  JobStatusBadge,
  JobStatusIcon,
  NodeKindIcon,
  JobCommand,
} from "@/components/app/status"
import { Button } from "@/components/ui/button"
import { PanelHeader, SidePanel } from "@/components/app/panels"
import { Checkbox } from "@/components/ui/checkbox"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select"
import { duration, timeAgo } from "@/lib/format"
import { useApi } from "@/api/use-api"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"
import { oneOf } from "@/lib/params"
import { LogView } from "@/components/app/log-view"
import { errorText, showError } from "@/lib/errors"
import { Pressable } from "@/components/ui/pressable"

const PRESETS = [
  "cargo test",
  "uname -a && nproc",
  "git log --oneline -5",
  "ls",
  "cargo build --release",
  "pnpm test",
]

function RunForm() {
  const nodesMap = useHub((s) => s.nodes)
  const upsertJob = useHub((s) => s.upsertJob)
  const projectId = useHub(currentProjectId)
  const projectName = useHub((s) =>
    projectId ? s.projects[projectId]?.name : undefined
  )
  const navigate = useNavigate()
  const online = sortNodes(nodesMap).filter(
    (n) => n.status === "online" && n.runs_jobs !== false
  )
  const [command, setCommand] = useState("")
  const [node, setNode] = useState<string>("auto")
  const [sync, setSync] = useState(false)
  const [affected, setAffected] = useState(false)
  const [stage, setStage] = useState("none")
  const [busy, setBusy] = useState(false)
  const secrets = useApi(() => api.secrets(projectId), [projectId], {
    needsProject: true,
  }).data
  const stages = secrets?.configured ? secrets.stages.map((s) => s.stage) : []
  const inputRef = useRef<HTMLInputElement>(null)

  const items = [
    { value: "auto", label: "Auto (placement policy)" },
    ...online.map((n) => ({ value: n.id, label: n.name })),
  ]

  // If the picked node goes offline, fall back to auto placement.
  const target =
    node === "auto" || online.some((n) => n.id === node) ? node : "auto"

  const submit = async (cmd = command) => {
    if ((!cmd.trim() && !affected) || busy) return
    setBusy(true)
    try {
      const job = await api.createJob({
        command: cmd.trim(),
        node: target,
        sync,
        ...(affected ? { affected: true } : {}),
        ...(projectId ? { project: projectId } : {}),
        ...(stages.includes(stage) ? { stage } : {}),
      })
      if ("skipped" in job) {
        toast("No tests to run", {
          description: `${job.reason} (${job.selection.changed_files} changed file${job.selection.changed_files === 1 ? "" : "s"}).`,
        })
        return
      }
      upsertJob(job)
      void navigate(`/jobs/${job.id}`)
      setCommand("")
    } catch (e) {
      showError("Couldn't start the job", e)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="flex flex-col gap-3 p-4">
      <form
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault()
          void submit()
        }}
      >
        <div className="relative">
          <span className="absolute top-1/2 left-3 -translate-y-1/2 font-mono text-sm text-muted-foreground">
            $
          </span>
          <Input
            ref={inputRef}
            value={command}
            onChange={(e) => setCommand(e.target.value)}
            placeholder={
              affected
                ? "uv run pytest -q {tests}  (empty: detected test commands)"
                : "cargo test -p orders"
            }
            className="h-10 pl-7 font-mono"
            autoFocus
          />
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <Select
            items={items}
            value={target}
            onValueChange={(v) => setNode((v as string) ?? "auto")}
          >
            <SelectTrigger className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem value="auto">
                  <SparklesIcon /> Auto (placement policy)
                </SelectItem>
              </SelectGroup>
              {online.length > 0 && <SelectSeparator />}
              <SelectGroup>
                {online.length > 0 && <SelectLabel>Online nodes</SelectLabel>}
                {online.map((n) => (
                  <SelectItem key={n.id} value={n.id}>
                    <NodeKindIcon kind={n.kind} /> {n.name}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
          {stages.length > 0 && (
            <Select
              items={[
                { value: "none", label: "No secrets" },
                ...stages.map((s) => ({ value: s, label: `${s} secrets` })),
              ]}
              value={stages.includes(stage) ? stage : "none"}
              onValueChange={(v) => setStage((v as string) ?? "none")}
            >
              <SelectTrigger
                className="w-auto"
                title="Run the command with this stage's secrets (gm run)"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="none">No secrets</SelectItem>
                {stages.map((s) => (
                  <SelectItem key={s} value={s}>
                    {s} secrets
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          )}
          <Label className="flex items-center gap-2 text-sm font-normal">
            <Checkbox
              checked={sync}
              onCheckedChange={(v) => setSync(v === true)}
            />
            Sync repo snapshot
          </Label>
          <Label
            className="flex items-center gap-2 text-sm font-normal"
            title="Trace the change vs the base through the code index and run only the tests it affects. {tests} in the command becomes the selected paths."
          >
            <Checkbox
              checked={affected}
              onCheckedChange={(v) => setAffected(v === true)}
            />
            Affected tests only
          </Label>
          {projectName && (
            <span
              className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground"
              title="Jobs run in this project. Switch it in the top bar."
            >
              <FolderGit2Icon className="size-3.5 shrink-0" />
              <span className="truncate font-mono">{projectName}</span>
            </span>
          )}
          <div className="flex-1" />
          <Button
            type="submit"
            disabled={busy || (!command.trim() && !affected)}
          >
            <PlayIcon /> Run <CornerDownLeftIcon className="opacity-60" />
          </Button>
        </div>
      </form>
      <div className="flex flex-wrap gap-1.5">
        {PRESETS.map((p) => (
          <Pressable
            key={p}
            onClick={() => {
              setCommand(p)
              inputRef.current?.focus()
            }}
            className="rounded-md border bg-muted/40 px-2 py-1 font-mono text-xs text-muted-foreground transition-colors hover:border-foreground/25 hover:text-foreground"
          >
            {p}
          </Pressable>
        ))}
      </div>
    </div>
  )
}

const JobRow = memo(function JobRow({
  j,
  active,
  now,
}: {
  j: Job
  active: boolean
  now: number
}) {
  const { search } = useLocation()
  return (
    <Link
      to={`/jobs/${j.id}${search}`}
      className={cn(
        "mx-2 flex items-center gap-3 rounded-lg px-3 py-2 transition-colors hover:bg-muted/50",
        active && "bg-muted hover:bg-muted"
      )}
    >
      <JobStatusIcon status={j.status} />
      <div className="min-w-0 flex-1">
        <div className="truncate font-mono text-[13px]">
          <JobCommand command={j.command} />
        </div>
        <div className="truncate text-xs text-muted-foreground">
          {j.project_name ? `${j.project_name} · ` : ""}
          {j.node_name} · {j.agent ? `by ${j.agent}` : j.placement}
          {j.stage ? ` · ${j.stage} secrets` : ""} ·{" "}
          {timeAgo(j.created_at, now)}
        </div>
      </div>
      <span className="font-mono text-xs text-muted-foreground tabular-nums">
        {j.started_at ? <Elapsed from={j.started_at} to={j.finished_at} /> : ""}
      </span>
    </Link>
  )
})

const NO_LINES: JobLogLine[] = []

/** How long something took, or has taken so far: only a running one ticks. */
function Elapsed({ from, to }: { from?: number | null; to?: number | null }) {
  if (!from) return duration(null)
  return to ? duration(to - from) : <Ticking from={from} />
}

function Ticking({ from }: { from: number }) {
  return duration(useNow(1000) - from)
}

function JobDetail({ id }: { id: string }) {
  const job = useHub((s) => s.jobs[id])
  const lines = useHub((s) => s.logs[id])
  const loadJob = useHub((s) => s.loadJob)
  const followLog = useHub((s) => s.followLog)
  const upsertJob = useHub((s) => s.upsertJob)
  const node = useHub((s) => (job ? s.nodes[job.node_id] : undefined))
  const [failed, setFailed] = useState<{ id: string; message: string } | null>(
    null
  )
  const error = failed?.id === id ? failed.message : null

  useEffect(() => {
    const unfollow = followLog(id)
    loadJob(id).catch((e: unknown) => setFailed({ id, message: errorText(e) }))
    return unfollow
  }, [id, loadJob, followLog])

  if (!job) {
    return (
      <EmptyState
        icon={TerminalSquareIcon}
        title={error ? "Job not found" : "Loading job…"}
      >
        {error}
      </EmptyState>
    )
  }

  const running = job.status === "running" || job.status === "queued"

  return (
    <div className="flex h-full min-h-0 flex-col gap-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <JobStatusBadge status={job.status} />
            <span className="font-mono text-xs text-muted-foreground">
              {job.id}
            </span>
          </div>
          <div className="mt-2 truncate font-mono text-lg font-medium">
            <span className="text-muted-foreground">$</span>{" "}
            <JobCommand command={job.command} />
          </div>
        </div>
        <div className="flex gap-2">
          <SoonButton size="sm" feature="Replay failed job locally" stage={1}>
            <HistoryIcon /> Replay locally
          </SoonButton>
          {running && (
            <Button
              size="sm"
              variant="destructive"
              onClick={() =>
                api
                  .cancelJob(job.id)
                  .then(upsertJob)
                  .catch((e: unknown) =>
                    toast.error("Cancel failed", { description: String(e) })
                  )
              }
            >
              <BanIcon /> Cancel
            </Button>
          )}
        </div>
      </div>

      <div
        className={cn(
          "grid grid-cols-2 gap-2 text-xs",
          job.project_name ? "md:grid-cols-6" : "md:grid-cols-5"
        )}
      >
        <Meta label="Asked by">{job.agent ?? "You"}</Meta>
        {job.project_name && (
          <Meta label="Project">
            <span className="flex items-center gap-1.5 font-mono">
              <FolderGit2Icon className="size-3.5 shrink-0" />
              {job.project_name}
            </span>
          </Meta>
        )}
        <Meta label="Node">
          <span className="flex items-center gap-1.5">
            {node && <NodeKindIcon kind={node.kind} className="size-3.5" />}
            {job.node_name}
          </span>
        </Meta>
        <Meta label="Duration">
          <span className="font-mono tabular-nums">
            <Elapsed from={job.started_at} to={job.finished_at} />
          </span>
        </Meta>
        <Meta label="Exit code">
          <span
            className={cn(
              "font-mono",
              job.exit_code === 0
                ? "text-success"
                : job.exit_code != null && "text-destructive"
            )}
          >
            {job.exit_code ?? "—"}
          </span>
        </Meta>
        <Meta label="Workspace">
          <span className="flex items-center gap-1.5">
            {job.sync ? (
              <>
                <FolderSyncIcon className="size-3.5" /> synced snapshot
              </>
            ) : (
              "node workdir"
            )}
            {job.stage ? ` · ${job.stage} secrets` : ""}
          </span>
        </Meta>
      </div>
      <div className="flex items-start gap-2 rounded-lg bg-muted/60 px-3 py-2 text-xs">
        <SparklesIcon className="mt-px size-3.5 shrink-0 text-muted-foreground" />
        <span>
          <span className="font-medium">Placement · {job.placement}.</span>{" "}
          <span className="text-muted-foreground">{job.placement_reason}</span>
        </span>
      </div>
      {job.selection && <SelectionNote s={job.selection} />}
      <div className="min-h-0 flex-1">
        <LogView key={id} lines={lines ?? NO_LINES} running={running} />
      </div>
    </div>
  )
}

function SelectionNote({ s }: { s: NonNullable<Job["selection"]> }) {
  const base = s.rev ?? s.base ?? s.base_sha?.slice(0, 10) ?? "base"
  return (
    <div className="flex items-start gap-2 rounded-lg bg-muted/60 px-3 py-2 text-xs">
      <TargetIcon className="mt-px size-3.5 shrink-0 text-muted-foreground" />
      <span>
        <span className="font-medium">
          Affected tests ·{" "}
          {s.full_suite
            ? "full suite."
            : `${s.tests.toLocaleString()} of ${s.tests_total.toLocaleString()} test files.`}
        </span>{" "}
        <span className="text-muted-foreground">
          {s.full_suite ??
            `Traced from ${s.changed_files} changed file${s.changed_files === 1 ? "" : "s"} vs ${base} in ${s.analyze_ms} ms.`}
          {s.uncovered > 0 &&
            ` ${s.uncovered} changed file${s.uncovered === 1 ? " is" : "s are"} in a language gittem doesn't index yet; run their suite separately.`}
          {!!s.unfollowed?.length &&
            ` Couldn't tell what uses ${s.unfollowed.slice(0, 3).join(", ").replaceAll("`", "")}${s.unfollowed.length > 3 ? ` and ${s.unfollowed.length - 3} more` : ""}; run the tests that cover it separately.`}
        </span>
      </span>
    </div>
  )
}

function Meta({
  label,
  children,
}: {
  label: string
  children: React.ReactNode
}) {
  return (
    <div className="rounded-lg bg-muted/50 px-3 py-2">
      <div className="text-muted-foreground">{label}</div>
      <div className="mt-0.5 truncate font-medium">{children}</div>
    </div>
  )
}

type Source = "all" | "machines" | "ci"

const SOURCES: { id: Source; label: string }[] = [
  { id: "all", label: "All" },
  { id: "machines", label: "Your machines" },
  { id: "ci", label: "GitHub Actions" },
]

/**
 * Every job in one history: commands run on your machines and CI runs from GitHub Actions
 * (the hub mirrors them). Both are "something ran, did it pass?", so they live together.
 */
export function JobsPage() {
  const { id } = useParams()
  const [params, setParams] = useSearchParams()
  const source = oneOf(
    params.get("source"),
    SOURCES.map((x) => x.id),
    "all"
  )
  const [q, setQ] = useState(params.get("q") ?? "")
  const jobsMap = useHub((s) => s.jobs)
  const jobs = useMemo(() => sortJobs(jobsMap), [jobsMap])
  const ci = useCiRuns()
  const now = useNow(10_000)
  const health = ciHealth(ci.runs)

  type Item =
    | { kind: "job"; at: number; job: Job }
    | { kind: "ci"; at: number; run: PipelineRun }
  const items = useMemo(() => {
    const ql = q.trim().toLowerCase()
    const out: Item[] = []
    if (source !== "ci")
      for (const job of jobs)
        if (
          !ql ||
          `${job.command} ${job.node_name} ${job.project_name ?? ""}`
            .toLowerCase()
            .includes(ql)
        )
          out.push({ kind: "job", at: job.created_at, job })
    if (source !== "machines")
      for (const run of ci.runs)
        if (
          !ql ||
          `${run.workflow} ${run.title} ${run.branch} ${run.actor} ${run.event} ${runState(run)}`
            .toLowerCase()
            .includes(ql)
        )
          out.push({ kind: "ci", at: ms(run.started_at), run })
    return out.sort((a, b) => b.at - a.at)
  }, [jobs, ci.runs, source, q])

  const first = items[0]
  const selected =
    id ??
    (first
      ? first.kind === "job"
        ? first.job.id
        : `ci-${first.run.id}`
      : undefined)
  const ciRun = selected?.startsWith("ci-")
    ? ci.runs.find((r) => `ci-${r.id}` === selected)
    : undefined

  const setSource = (v: Source) =>
    setParams(
      (p) => {
        if (v === "all") p.delete("source")
        else p.set("source", v)
        return p
      },
      { replace: true }
    )

  return (
    <Page className="min-h-0 max-w-none flex-1">
      <PageHeader
        title="Jobs"
        actions={
          <>
            {ci.runs.length > 0 && (
              <Pressable
                onClick={() => setSource("ci")}
                title="GitHub Actions: passed vs failed over the latest runs"
                className="hidden items-center gap-2 rounded-lg border px-3 py-1.5 text-xs hover:bg-muted lg:flex"
              >
                <GithubIcon className="size-3.5 text-muted-foreground" />
                CI{" "}
                <b
                  className={cn(
                    "font-mono",
                    health.rate !== null &&
                      (health.rate < 80
                        ? "text-destructive"
                        : health.rate < 95 && "text-warning")
                  )}
                >
                  {health.rate ?? "—"}%
                </b>
                <span className="text-muted-foreground">
                  passed · {health.running} running
                </span>
              </Pressable>
            )}
            <PreviewOnly>
              <div className="hidden items-center gap-3 rounded-lg border bg-card px-3 py-1.5 text-xs lg:flex">
                <DatabaseZapIcon className="size-3.5 text-muted-foreground" />
                <span>
                  Cache hits <b className="font-mono">0</b>{" "}
                  <span className="text-muted-foreground">/ 0</span>
                </span>
                <PreviewBadge />
              </div>
            </PreviewOnly>
            <SoonButton feature="Affected tests only" stage={1}>
              <FlaskConicalIcon /> Affected tests only
            </SoonButton>
          </>
        }
      />
      <SidePanel
        side="left"
        className="w-[380px] 2xl:w-[420px]"
        inlineClassName="flex max-h-[640px] shrink-0 flex-col overflow-hidden rounded-xl border bg-card"
      >
        <PanelHeader className="border-b border-border/60">
          <TerminalSquareIcon className="size-4 text-muted-foreground" /> Run a
          command
        </PanelHeader>
        <RunForm />
        <PanelHeader
          className="border-t border-border/60 text-muted-foreground"
          right={
            <span className="font-mono text-xs tabular-nums">
              {items.length}
            </span>
          }
        >
          History
        </PanelHeader>
        <div className="flex flex-col gap-2 px-3 pb-2">
          <div className="flex gap-1 rounded-lg bg-muted/60 p-0.5 text-xs">
            {SOURCES.map((x) => (
              <Pressable
                key={x.id}
                aria-pressed={source === x.id}
                onClick={() => setSource(x.id)}
                className={cn(
                  "flex-1 rounded-md px-2 py-1 transition-colors",
                  source === x.id
                    ? "bg-background font-medium text-foreground shadow-xs"
                    : "text-muted-foreground hover:text-foreground"
                )}
              >
                {x.label}
              </Pressable>
            ))}
          </div>
          <Input
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder="Filter by command, workflow, branch…"
            className="h-8 text-xs"
          />
        </div>
        <div className="gm-scroll flex min-h-0 flex-1 flex-col gap-px overflow-auto pb-2">
          {items.length === 0 && (
            <div className="p-6 text-center text-sm text-muted-foreground">
              {q
                ? "Nothing matches."
                : source === "ci"
                  ? ci.repo
                    ? "No CI runs yet."
                    : "This project isn't on GitHub, so it has no CI runs here."
                  : "No jobs yet. Try a preset above."}
            </div>
          )}
          {items.map((it) =>
            it.kind === "job" ? (
              <JobRow
                key={it.job.id}
                j={it.job}
                active={it.job.id === selected}
                now={now}
              />
            ) : (
              <CiRunRow
                key={`ci-${it.run.id}`}
                r={it.run}
                active={`ci-${it.run.id}` === selected}
                now={now}
              />
            )
          )}
        </div>
      </SidePanel>
      <div className="min-h-0 flex-1">
        {selected?.startsWith("ci-") ? (
          ci.loading && !ciRun ? null : (
            <CiRunDetail r={ciRun} runs={ci.runs} now={now} />
          )
        ) : selected ? (
          <JobDetail id={selected} />
        ) : (
          <EmptyState icon={TerminalSquareIcon} title="No job selected">
            Run a command to see its output stream here. <Mono>Auto</Mono>{" "}
            placement picks the best node.
          </EmptyState>
        )}
      </div>
    </Page>
  )
}
