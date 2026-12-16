import { useState } from "react"
import {
  AlertTriangleIcon,
  ArrowRightIcon,
  CheckCircle2Icon,
  FileCode2Icon,
  GitCompareIcon,
  ImportIcon,
  PlayIcon,
  RefreshCwIcon,
  WavesIcon,
} from "lucide-react"

import { CodeView } from "@/components/app/code-view"
import { Pill, Segmented } from "@/components/app/mock-ui"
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
  CI_IMPORTS,
  CI_SOURCES,
  CUTOVER,
  type CiSource,
  type Compat,
  type ParityStep,
} from "@/mock/ci-import"

const COMPAT_META: Record<
  Compat,
  { mark: string; label: string; cls: string }
> = {
  native: { mark: "✓", label: "native", cls: "text-success" },
  adapted: { mark: "≈", label: "adapted", cls: "text-foreground" },
  attention: { mark: "✗", label: "needs attention", cls: "text-warning" },
}

function secs(ms: number) {
  const s = ms / 1000
  return s >= 60
    ? `${Math.floor(s / 60)}m ${Math.round(s % 60)}s`
    : `${s.toFixed(s < 10 ? 1 : 0)}s`
}

function CompatCounts({
  native,
  adapted,
  attention,
}: {
  native: number
  adapted: number
  attention: number
}) {
  return (
    <span className="flex items-center gap-2.5 font-mono text-[11px] tabular-nums">
      <span className="text-success">✓ {native}</span>
      <span className="text-foreground">≈ {adapted}</span>
      <span className={attention ? "text-warning" : "text-muted-foreground"}>
        ✗ {attention}
      </span>
    </span>
  )
}

function Mapping({ source }: { source: CiSource }) {
  const imp = CI_IMPORTS[source]
  return (
    <Card className="gap-0 overflow-hidden py-0">
      <div className="grid lg:grid-cols-2 lg:divide-x">
        <div className="min-w-0">
          <div className="flex items-center gap-2 border-b px-4 py-2 text-[11px] text-muted-foreground">
            <FileCode2Icon className="size-3.5" />
            <span className="font-medium text-foreground">{source}</span>
            <Mono className="truncate">{imp.original.file}</Mono>
          </div>
          <CodeView
            content={imp.original.code}
            className="h-[420px] py-2 text-[11.5px]"
          />
        </div>
        <div className="min-w-0 border-t lg:border-t-0">
          <div className="flex items-center gap-2 border-b px-4 py-2 text-[11px] text-muted-foreground">
            <ArrowRightIcon className="size-3.5" />
            <span className="font-medium text-foreground">gittem</span>
            <Mono>.gittem/env.yaml</Mono>
            <Pill className="ml-auto">generated · editable</Pill>
          </div>
          <CodeView
            content={imp.mapped}
            className="h-[420px] py-2 text-[11.5px]"
          />
        </div>
      </div>
    </Card>
  )
}

function CompatReport({ source }: { source: CiSource }) {
  const rows = CI_IMPORTS[source].compat
  return (
    <Card className="gap-0 py-0">
      <div className="flex items-center justify-between border-b px-4 py-2.5">
        <span className="text-sm font-medium">Compatibility report</span>
        <CompatCounts
          native={rows.filter((r) => r.compat === "native").length}
          adapted={rows.filter((r) => r.compat === "adapted").length}
          attention={rows.filter((r) => r.compat === "attention").length}
        />
      </div>
      {rows.map((r) => {
        const m = COMPAT_META[r.compat]
        return (
          <div
            key={r.source}
            className="grid gap-x-4 gap-y-0.5 border-b px-4 py-2 last:border-0 md:grid-cols-[18px_minmax(0,1.1fr)_minmax(0,0.9fr)_minmax(0,1.4fr)] md:items-center"
          >
            <span
              className={cn("font-mono text-sm font-semibold", m.cls)}
              title={m.label}
            >
              {m.mark}
            </span>
            <Mono className="truncate text-xs">{r.source}</Mono>
            <span className="flex min-w-0 items-center gap-1.5 text-xs">
              <ArrowRightIcon className="size-3 shrink-0 text-muted-foreground" />
              <Mono className="truncate">{r.target}</Mono>
            </span>
            <span
              className={cn(
                "text-xs",
                r.compat === "attention"
                  ? "text-foreground"
                  : "text-muted-foreground"
              )}
            >
              {r.note}
            </span>
          </div>
        )
      })}
    </Card>
  )
}

function Parity({ source }: { source: CiSource }) {
  const p = CI_IMPORTS[source].parity
  const steps: ParityStep[] = p.steps
  const matched = steps.filter(
    (s) => s.exit[0] === s.exit[1] && s.outputs !== "differs"
  ).length
  const oldTotal = steps.reduce((a, s) => a + s.oldMs, 0)
  const newTotal = steps.reduce((a, s) => a + s.newMs, 0)
  const speedup = (oldTotal / newTotal).toFixed(1)
  const max = Math.max(...steps.map((s) => s.oldMs))
  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <CardTitle className="flex items-center gap-2">
            <GitCompareIcon className="size-4 text-muted-foreground" /> Parity
            check
          </CardTitle>
          <Button
            size="sm"
            onClick={() => soon("Parity checks against the old CI")}
          >
            <PlayIcon /> Run parity check
          </Button>
        </div>
        <CardDescription>
          Same commit on both systems:{" "}
          <Mono className="text-foreground">{p.old}</Mono> vs gittem,{" "}
          <Mono>{p.run}</Mono>. Steps, exit codes, outputs, artifacts and
          durations compared.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg border border-success/30 bg-success/[0.06] px-3 py-2 text-sm">
          <CheckCircle2Icon className="size-4 text-success" />
          <span className="font-medium">
            {matched}/{steps.length} steps match
          </span>
          <span className="text-muted-foreground">·</span>
          <span>artifacts identical (sha256)</span>
          <span className="text-muted-foreground">·</span>
          <span>
            <span className="font-mono tabular-nums">{speedup}x</span> faster
            with cache
          </span>
          <span className="ml-auto font-mono text-xs text-muted-foreground tabular-nums">
            {secs(oldTotal)} → {secs(newTotal)}
          </span>
        </div>
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Step</TableHead>
              <TableHead className="w-[38%]">
                Duration · old vs gittem
              </TableHead>
              <TableHead>Exit</TableHead>
              <TableHead>Outputs</TableHead>
              <TableHead className="hidden md:table-cell">Artifact</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {steps.map((s) => (
              <TableRow key={s.step}>
                <TableCell>
                  <Mono className="text-xs">{s.step}</Mono>
                </TableCell>
                <TableCell>
                  <div className="flex flex-col gap-1">
                    <div className="flex items-center gap-2">
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                        <div
                          className="h-full rounded-full bg-muted-foreground/40"
                          style={{ width: `${(s.oldMs / max) * 100}%` }}
                        />
                      </div>
                      <span className="w-14 text-right font-mono text-[11px] text-muted-foreground tabular-nums">
                        {secs(s.oldMs)}
                      </span>
                    </div>
                    <div className="flex items-center gap-2">
                      <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                        <div
                          className="h-full rounded-full bg-foreground/75"
                          style={{ width: `${(s.newMs / max) * 100}%` }}
                        />
                      </div>
                      <span className="w-14 text-right font-mono text-[11px] tabular-nums">
                        {secs(s.newMs)}
                      </span>
                    </div>
                  </div>
                </TableCell>
                <TableCell>
                  <Mono
                    className={cn(
                      "text-xs",
                      s.exit[0] === s.exit[1]
                        ? "text-success"
                        : "text-destructive"
                    )}
                  >
                    {s.exit[0]} · {s.exit[1]}
                  </Mono>
                </TableCell>
                <TableCell>
                  <span
                    className={cn(
                      "text-xs",
                      s.outputs === "differs"
                        ? "text-destructive"
                        : s.outputs === "identical"
                          ? "text-success"
                          : "text-foreground"
                    )}
                  >
                    {s.outputs}
                  </span>
                </TableCell>
                <TableCell className="hidden md:table-cell">
                  {s.artifact ? (
                    <Mono className="text-[11px] text-muted-foreground">
                      {s.artifact} ✓
                    </Mono>
                  ) : (
                    <span className="text-xs text-muted-foreground">—</span>
                  )}
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
        <div className="text-[11px] text-muted-foreground">
          “equivalent” means the same tests passed with different ordering or
          timestamps in the log. Logs are normalized (paths, timings, run ids)
          before comparing.
        </div>
      </CardContent>
    </Card>
  )
}

function Cutover() {
  return (
    <Card>
      <CardHeader>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <CardTitle className="flex items-center gap-2">
            <WavesIcon className="size-4 text-muted-foreground" /> Cutover plan
          </CardTitle>
          <Button
            size="sm"
            onClick={() => soon("Shadow mode for imported pipelines")}
          >
            Start shadow mode
          </Button>
        </div>
        <CardDescription>
          Move without a freeze: run both, compare, switch when parity holds,
          roll back with one click.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col">
        {CUTOVER.map((c, i) => (
          <div key={c.stage} className="relative flex gap-3 pb-4 last:pb-0">
            {i < CUTOVER.length - 1 && (
              <div className="absolute top-5 left-[9.5px] h-full w-px bg-border" />
            )}
            <span
              className={cn(
                "z-10 flex size-5 shrink-0 items-center justify-center rounded-full border bg-card font-mono text-[10px]",
                c.state === "active" &&
                  "border-foreground bg-foreground text-background"
              )}
            >
              {i + 1}
            </span>
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                <span className="text-sm font-medium">{c.stage}</span>
                {c.state === "active" && (
                  <Pill className="border-success/30 bg-success/10 text-success">
                    active
                  </Pill>
                )}
                {c.state === "next" && <Pill>next</Pill>}
              </div>
              <div className="text-xs text-muted-foreground">{c.detail}</div>
              <div className="mt-0.5 font-mono text-[11px] text-foreground/70">
                {c.meta}
              </div>
            </div>
          </div>
        ))}
      </CardContent>
    </Card>
  )
}

export function CiImportPage() {
  const [source, setSource] = useState<CiSource>("Jenkins")
  const [pipelineIdx, setPipelineIdx] = useState(0)
  const imp = CI_IMPORTS[source]
  const totals = imp.pipelines.reduce(
    (a, p) => ({
      native: a.native + p.native,
      adapted: a.adapted + p.adapted,
      attention: a.attention + p.attention,
    }),
    { native: 0, adapted: 0, attention: 0 }
  )
  const steps = totals.native + totals.adapted + totals.attention

  return (
    <Page>
      <PageHeader
        icon={ImportIcon}
        title="Import CI/CD"
        badge={<PreviewBadge />}
        description="Bring your pipelines from Jenkins, GitHub Actions or GitLab CI. gittem reads them, maps every step to env.yaml, proves the jobs run the same way, and switches over when you're ready."
        actions={
          <>
            <SoonButton feature="Re-scanning CI configuration">
              <RefreshCwIcon /> Re-scan
            </SoonButton>
            <Button onClick={() => soon("Connecting a CI system to import")}>
              <ImportIcon /> Connect CI
            </Button>
          </>
        }
      />
      <PreviewBanner>
        The importer is an integration: it reads pipeline files, run history and
        credentials metadata (never secret values) and writes a reviewable
        intent with the generated <Mono>env.yaml</Mono>.
      </PreviewBanner>

      <div className="flex flex-wrap items-center gap-3">
        <Segmented
          value={source}
          options={CI_SOURCES}
          onChange={(s) => {
            setSource(s)
            setPipelineIdx(0)
          }}
        />
        <span className="text-xs text-muted-foreground">{imp.found}</span>
      </div>

      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Pipelines detected"
          value={imp.pipelines.length}
          hint={`${imp.pipelines.reduce((a, p) => a + p.runs30d, 0)} runs in the last 30 days`}
        />
        <Stat
          label="Steps native"
          icon={CheckCircle2Icon}
          tone="success"
          value={`${Math.round((totals.native / steps) * 100)}%`}
          hint={`${totals.native} of ${steps} steps run unchanged`}
        />
        <Stat
          label="Adapted"
          value={totals.adapted}
          hint="mapped to a gittem concept"
        />
        <Stat
          label="Needs attention"
          icon={AlertTriangleIcon}
          tone={totals.attention ? "warning" : "default"}
          value={totals.attention}
          hint="an agent proposes a fix for each"
        />
      </div>

      <div className="grid gap-6 xl:grid-cols-[340px_1fr]">
        <div className="flex flex-col gap-3">
          <SectionTitle>Detected pipelines</SectionTitle>
          <Card className="gap-0 py-0">
            {imp.pipelines.map((p, i) => (
              <button
                key={p.name}
                type="button"
                onClick={() => setPipelineIdx(i)}
                className={cn(
                  "flex flex-col gap-1 border-b px-4 py-2.5 text-left transition-colors last:border-0 hover:bg-muted/40",
                  i === pipelineIdx && "bg-muted/60"
                )}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate text-sm font-medium">{p.name}</span>
                  <CompatCounts
                    native={p.native}
                    adapted={p.adapted}
                    attention={p.attention}
                  />
                </div>
                <Mono className="truncate text-[11px] text-muted-foreground">
                  {p.file}
                </Mono>
                <div className="text-[11px] text-muted-foreground">
                  {p.jobs} jobs · {p.triggers} · {p.runs30d} runs/30d
                </div>
              </button>
            ))}
          </Card>
          <SectionTitle>Understood from {source}</SectionTitle>
          <div className="flex flex-wrap gap-1.5">
            {imp.concepts.map((c) => (
              <Pill key={c}>{c}</Pill>
            ))}
          </div>
        </div>

        <div className="flex min-w-0 flex-col gap-3">
          <SectionTitle
            right={
              <SoonButton size="sm" feature="Opening an import intent">
                Open as intent
              </SoonButton>
            }
          >
            Mapping preview · {imp.pipelines[pipelineIdx].name}
            {pipelineIdx > 0 && (
              <span className="ml-1.5 font-normal">
                (showing the sample mapping for {imp.pipelines[0].name})
              </span>
            )}
          </SectionTitle>
          <Mapping source={source} />
          <CompatReport source={source} />
        </div>
      </div>

      <div className="grid gap-6 xl:grid-cols-[1fr_400px]">
        <Parity source={source} />
        <Cutover />
      </div>
    </Page>
  )
}
