import { useDeferredValue, useEffect, useMemo, useState } from "react"
import { useSearchParams } from "react-router"
import {
  ArrowUpIcon,
  BoxesIcon,
  CopyIcon,
  DownloadIcon,
  ExternalLinkIcon,
  FileWarningIcon,
  HistoryIcon,
  Loader2Icon,
  RefreshCwIcon,
  ScaleIcon,
  SearchIcon,
  ShieldAlertIcon,
  TriangleAlertIcon,
} from "lucide-react"
import { toast } from "sonner"

import { api } from "@/api/client"
import { useHub } from "@/api/store"
import type {
  DepComponent,
  DepVuln,
  DepsInventory,
  Ecosystem,
  LicenseClass,
  LicenseFinding,
} from "@/api/types"
import { useApi } from "@/api/use-api"
import {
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
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu"
import { Input } from "@/components/ui/input"
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip"
import { duration, num, timeAgo } from "@/lib/format"
import { useNow } from "@/lib/use-now"
import { cn } from "@/lib/utils"
import { oneOf } from "@/lib/params"
import { showError } from "@/lib/errors"

const ECO_LABEL: Record<Ecosystem, string> = {
  pypi: "PyPI",
  npm: "npm",
  cargo: "Cargo",
  golang: "Go",
  nuget: "NuGet",
}

const CLASS_LABEL: Record<LicenseClass, string> = {
  public_domain: "Public domain",
  permissive: "Permissive",
  weak_copyleft: "Weak copyleft",
  strong_copyleft: "Strong copyleft",
  network_copyleft: "Network copyleft",
  restricted: "Restricted",
  unknown: "Unknown",
}

const CLASS_HELP: Record<LicenseClass, string> = {
  public_domain: "No conditions worth tracking.",
  permissive:
    "Use, change and ship freely; keep the copyright and license notice.",
  weak_copyleft:
    "Changes to this package's own files must be shared under its license; your code stays yours (link LGPL dynamically).",
  strong_copyleft:
    "A distributed program that includes it must be released under the same license.",
  network_copyleft:
    "Like strong copyleft, and letting users use it over a network counts as distributing it.",
  restricted:
    "Source-available or non-commercial terms: commercial use or offering it as a service may be prohibited.",
  unknown:
    "No license found or not recognized: by default you have no right to use or ship it.",
}

const SEV_RANK: Record<string, number> = {
  critical: 0,
  high: 1,
  moderate: 2,
  low: 3,
}
const sevRank = (s: string | null | undefined) => SEV_RANK[s ?? ""] ?? 4

function SeverityBadge({ s }: { s: string | null }) {
  const cls =
    s === "critical"
      ? "bg-destructive text-white"
      : s === "high"
        ? "bg-destructive/15 text-destructive"
        : s === "moderate"
          ? "bg-warning/15 text-warning"
          : "bg-muted text-muted-foreground"
  return (
    <span
      className={cn(
        "inline-flex h-5 items-center rounded-md px-1.5 text-[11px] font-medium capitalize",
        cls
      )}
    >
      {s ?? "unrated"}
    </span>
  )
}

function LicenseBadge({ c }: { c: DepComponent }) {
  const tone =
    c.license_class === "strong_copyleft" ||
    c.license_class === "network_copyleft" ||
    c.license_class === "restricted"
      ? "border-destructive/40 text-destructive"
      : c.license_class === "weak_copyleft" || c.license_class === "unknown"
        ? "border-warning/50 text-warning"
        : "text-muted-foreground"
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <span
            className={cn(
              "inline-flex h-5 max-w-44 items-center truncate rounded-md border px-1.5 font-mono text-[11px]",
              tone
            )}
          />
        }
      >
        {c.license ?? "unknown"}
      </TooltipTrigger>
      <TooltipContent className="max-w-xs">
        <span className="font-medium">{CLASS_LABEL[c.license_class]}.</span>{" "}
        {CLASS_HELP[c.license_class]}
      </TooltipContent>
    </Tooltip>
  )
}

const iso = (s?: string | null) => (s ? Date.parse(s) : null)

/** "3y ago" style ages for release dates (timeAgo stops at days). */
function age(ms: number | null, now: number): string {
  if (!ms) return "—"
  const d = (now - ms) / 86_400_000
  if (d < 1) return timeAgo(ms, now)
  if (d < 60) return `${Math.round(d)}d ago`
  if (d < 730) return `${Math.round(d / 30.4)}mo ago`
  return `${(d / 365).toFixed(d < 3650 ? 1 : 0)}y ago`
}

function registryUrl(c: DepComponent): string | null {
  const n = encodeURIComponent
  switch (c.ecosystem) {
    case "pypi":
      return `https://pypi.org/project/${c.name}/${c.version}/`
    case "npm":
      return `https://www.npmjs.com/package/${c.name}/v/${c.version}`
    case "cargo":
      return `https://crates.io/crates/${c.name}/${c.version}`
    case "nuget":
      return `https://www.nuget.org/packages/${c.name}/${c.version}`
    case "golang":
      return `https://pkg.go.dev/${c.name}@${n(c.version)}`
  }
}

const FILTER_IDS = [
  "attention",
  "all",
  "vulnerable",
  "license",
  "outdated",
  "direct",
  "dev",
] as const

/** What deserves a look first: vulnerabilities, then license problems, then deprecated, then direct. */
function attention(c: DepComponent, lic: Map<string, LicenseFinding>): number {
  const v = c.vulns?.length
    ? 10 - Math.min(...c.vulns.map((x) => sevRank(x.severity))) * 2
    : 0
  const f = lic.get(c.purl)
  const l = f?.severity === "error" ? 6 : f?.severity === "warning" ? 3 : 0
  return v * 10 + l * 3 + (c.deprecated ? 4 : 0) + (c.direct ? 1 : 0)
}

const PAGE = 100

export function DependenciesPage() {
  const depsVersion = useHub((s) => s.depsVersion)
  const project = useHub((s) => s.selectedProject)
  const [rescan, setRescan] = useState(0)
  const { data, error, loading, reload } = useApi(
    () => api.deps(rescan > 0),
    [depsVersion, project, rescan]
  )
  const [params, setParams] = useSearchParams()
  const filter = oneOf(params.get("filter"), FILTER_IDS, "attention")
  const eco = params.get("eco") ?? "all"
  const [query, setQuery] = useState("")
  const q = useDeferredValue(query.trim().toLowerCase())
  // How many rows to show; back to one page whenever the filters change.
  const [paging, setPaging] = useState({ key: "", n: PAGE })
  const [open, setOpen] = useState<string | null>(params.get("pkg"))
  const now = useNow(60_000)

  // While the hub looks packages up, ask again now and then (an event also arrives when it's done).
  useEffect(() => {
    if (data?.enrichment.status !== "running") return
    const t = setInterval(reload, 15_000)
    return () => clearInterval(t)
  }, [data?.enrichment.status, reload])

  const set = (k: string, v: string | null) =>
    setParams(
      (p) => {
        if (v === null) p.delete(k)
        else p.set(k, v)
        return p
      },
      { replace: true }
    )

  const lic = useMemo(() => {
    const m = new Map<string, LicenseFinding>()
    for (const f of data?.findings ?? []) if (!m.has(f.purl)) m.set(f.purl, f)
    return m
  }, [data])

  const rows = useMemo(() => {
    if (!data) return []
    let r = data.components
    if (eco !== "all") r = r.filter((c) => c.ecosystem === eco)
    if (q)
      r = r.filter(
        (c) =>
          c.name.toLowerCase().includes(q) ||
          (c.license ?? "").toLowerCase().includes(q)
      )
    switch (filter) {
      case "vulnerable":
        r = r.filter((c) => c.vulns?.length)
        break
      case "license":
        r = r.filter((c) => {
          const f = lic.get(c.purl)
          return f && f.severity !== "info"
        })
        break
      case "outdated":
        r = r.filter((c) => c.latest && c.latest !== c.version)
        break
      case "direct":
        r = r.filter((c) => c.direct)
        break
      case "dev":
        r = r.filter((c) => c.dev)
        break
    }
    const sorted = [...r]
    if (filter === "all" || filter === "direct" || filter === "dev")
      sorted.sort((a, b) => a.name.localeCompare(b.name))
    else
      sorted.sort(
        (a, b) =>
          attention(b, lic) - attention(a, lic) || a.name.localeCompare(b.name)
      )
    return sorted
  }, [data, eco, q, filter, lic])

  const pageKey = `${filter}|${eco}|${q}`
  const shown = paging.key === pageKey ? paging.n : PAGE

  const download = async (format: "cyclonedx" | "spdx") => {
    try {
      const { name, blob } = await api.depsSbom(format)
      const a = document.createElement("a")
      a.href = URL.createObjectURL(blob)
      a.download = name
      a.click()
      URL.revokeObjectURL(a.href)
    } catch (e) {
      showError("Couldn't create the SBOM", e)
    }
  }

  const openPkg = (purl: string | null) => {
    setOpen(purl)
    set("pkg", purl)
  }

  const s = data?.summary
  const ecos = Object.keys(s?.by_ecosystem ?? {})
  const sev = s?.vulns_by_severity ?? {}

  return (
    <Page>
      <PageHeader
        icon={BoxesIcon}
        title="Dependencies"
        description="Every third-party package your lockfiles pin, in one place: what license it carries and whether that fits yours, how old it is, what's newer, and which known vulnerabilities affect the exact version you use."
        actions={
          <>
            <Button
              variant="outline"
              size="sm"
              onClick={() => setRescan((n) => n + 1)}
              disabled={loading}
            >
              <RefreshCwIcon className={cn(loading && "animate-spin")} /> Rescan
            </Button>
            <DropdownMenu>
              <DropdownMenuTrigger
                render={<Button size="sm" disabled={!data} />}
              >
                <DownloadIcon /> SBOM
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem onClick={() => void download("cyclonedx")}>
                  CycloneDX 1.6 (JSON)
                </DropdownMenuItem>
                <DropdownMenuItem onClick={() => void download("spdx")}>
                  SPDX 2.3 (JSON)
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </>
        }
      />

      {error && !data && (
        <EmptyState icon={BoxesIcon} title="Couldn't read the dependencies">
          {error}
        </EmptyState>
      )}
      {!data && !error && (
        <div className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2Icon className="size-4 animate-spin" /> Reading lockfiles…
        </div>
      )}

      {data && data.components.length === 0 && (
        <EmptyState icon={BoxesIcon} title="No lockfiles found">
          gittem reads uv.lock, requirements*.txt, Cargo.lock, pnpm-lock.yaml,
          package-lock.json, packages.lock.json (NuGet) and go.sum.
          {data.unsupported.length > 0 &&
            ` Found but not read yet: ${data.unsupported.join(", ")}.`}
        </EmptyState>
      )}

      {data && s && data.components.length > 0 && (
        <>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
            <span>
              Project license:{" "}
              <span className="font-medium text-foreground">
                {data.project.spdx ?? "none declared"}
              </span>
              {!data.project.spdx && " (treated as all rights reserved)"}
              {data.project.source && <> · {data.project.source}</>}
            </span>
            <span>
              Distribution:{" "}
              <span className="text-foreground">{data.distribution}</span>
            </span>
            <span>
              {data.lockfiles.length} lockfile
              {data.lockfiles.length === 1 ? "" : "s"} · read in{" "}
              {duration(data.duration_ms)}
            </span>
            <EnrichmentStatus inv={data} now={now} />
          </div>

          <div className="grid grid-cols-2 gap-3 lg:grid-cols-5">
            <Stat
              label="Packages"
              value={num(s.total)}
              hint={`${num(s.direct)} direct · ${num(s.dev)} dev-only`}
              icon={BoxesIcon}
            />
            <Stat
              label="Vulnerable"
              value={num(s.vulnerable)}
              tone={s.vulnerable ? "destructive" : "success"}
              icon={ShieldAlertIcon}
              hint={
                s.vulns
                  ? ["critical", "high", "moderate", "low"]
                      .filter((k) => sev[k])
                      .map((k) => `${sev[k]} ${k}`)
                      .join(" · ") || `${s.vulns} advisories`
                  : "no known advisories"
              }
            />
            <Stat
              label="License issues"
              value={num(s.license_errors + s.license_warnings)}
              tone={
                s.license_errors
                  ? "destructive"
                  : s.license_warnings
                    ? "warning"
                    : "success"
              }
              icon={ScaleIcon}
              hint={`${s.license_errors} errors · ${s.license_warnings} warnings · ${Math.round((100 * s.license_known) / Math.max(1, s.total))}% known`}
            />
            <Stat
              label="Outdated"
              value={num(s.outdated)}
              icon={ArrowUpIcon}
              hint="a newer release exists"
            />
            <Stat
              label="Deprecated"
              value={num(s.deprecated)}
              tone={s.deprecated ? "warning" : "default"}
              icon={FileWarningIcon}
              hint="marked by their authors"
            />
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Tabs
              value={filter}
              onValueChange={(v) =>
                set("filter", v === "attention" ? null : (v as string))
              }
            >
              <TabsList>
                <TabsTrigger value="attention">Needs attention</TabsTrigger>
                <TabsTrigger value="vulnerable">Vulnerable</TabsTrigger>
                <TabsTrigger value="license">License</TabsTrigger>
                <TabsTrigger value="outdated">Outdated</TabsTrigger>
                <TabsTrigger value="direct">Direct</TabsTrigger>
                <TabsTrigger value="dev">Dev</TabsTrigger>
                <TabsTrigger value="all">All</TabsTrigger>
              </TabsList>
            </Tabs>
            {ecos.length > 1 && (
              <Tabs
                value={eco}
                onValueChange={(v) =>
                  set("eco", v === "all" ? null : (v as string))
                }
              >
                <TabsList>
                  <TabsTrigger value="all">All</TabsTrigger>
                  {ecos.map((e) => (
                    <TabsTrigger key={e} value={e}>
                      {ECO_LABEL[e as Ecosystem] ?? e}{" "}
                      <span className="text-muted-foreground tabular-nums">
                        {num(s.by_ecosystem[e])}
                      </span>
                    </TabsTrigger>
                  ))}
                </TabsList>
              </Tabs>
            )}
            <div className="relative ml-auto w-full max-w-64">
              <SearchIcon className="absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground" />
              <Input
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="Filter by name or license"
                className="h-8 pl-8"
              />
            </div>
          </div>

          {rows.length === 0 ? (
            <EmptyState icon={BoxesIcon} title="Nothing here">
              No package matches this view.
            </EmptyState>
          ) : (
            <div className="overflow-hidden rounded-xl border">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Package</TableHead>
                    <TableHead>Version</TableHead>
                    <TableHead>Released</TableHead>
                    <TableHead>License</TableHead>
                    <TableHead>Security</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {rows.slice(0, shown).map((c) => (
                    <DepRow
                      key={c.purl}
                      c={c}
                      finding={lic.get(c.purl)}
                      now={now}
                      onOpen={() => openPkg(c.purl)}
                    />
                  ))}
                </TableBody>
              </Table>
              {rows.length > shown && (
                <div className="flex items-center justify-center gap-3 border-t py-2 text-xs text-muted-foreground">
                  Showing {num(shown)} of {num(rows.length)}
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() =>
                      setPaging({ key: pageKey, n: shown + PAGE * 5 })
                    }
                  >
                    Show more
                  </Button>
                </div>
              )}
            </div>
          )}
          {data.unsupported.length > 0 && (
            <p className="text-xs text-muted-foreground">
              Found but not read yet: {data.unsupported.join(", ")}.
            </p>
          )}
        </>
      )}

      <PackageSheet
        purl={open}
        inv={data}
        onClose={() => openPkg(null)}
        now={now}
      />
    </Page>
  )
}

function EnrichmentStatus({ inv, now }: { inv: DepsInventory; now: number }) {
  const e = inv.enrichment
  if (e.status === "running")
    return (
      <span className="flex items-center gap-1.5">
        <Loader2Icon className="size-3 animate-spin" /> Looking up release dates
        and advisories…
      </span>
    )
  if (e.status === "offline")
    return <span>Offline: no registry lookups (GITTEM_OFFLINE)</span>
  if (!e.at) return null
  return (
    <span title={e.errors.join("\n") || undefined}>
      Registry data from {timeAgo(e.at, now)} · {num(e.looked_up)} public
      packages
      {e.status === "partial" && " (partial)"}
    </span>
  )
}

function DepRow({
  c,
  finding,
  now,
  onOpen,
}: {
  c: DepComponent
  finding?: LicenseFinding
  now: number
  onOpen: () => void
}) {
  const vulns = c.vulns ?? []
  const worst = vulns[0]?.severity ?? null
  const behind = c.latest && c.latest !== c.version
  return (
    <TableRow className="cursor-pointer" onClick={onOpen}>
      <TableCell className="max-w-80">
        <div className="flex min-w-0 items-center gap-2">
          <span className="truncate font-medium">{c.name}</span>
          <span className="shrink-0 text-[11px] text-muted-foreground">
            {ECO_LABEL[c.ecosystem]}
          </span>
          {c.direct && (
            <Badge variant="outline" className="h-4 px-1 text-[10px]">
              direct
            </Badge>
          )}
          {c.dev && (
            <Badge variant="secondary" className="h-4 px-1 text-[10px]">
              dev
            </Badge>
          )}
          {c.deprecated && (
            <Tooltip>
              <TooltipTrigger render={<span />}>
                <TriangleAlertIcon className="size-3.5 text-warning" />
              </TooltipTrigger>
              <TooltipContent className="max-w-xs">
                Deprecated: {c.deprecated}
              </TooltipContent>
            </Tooltip>
          )}
        </div>
      </TableCell>
      <TableCell className="font-mono text-xs whitespace-nowrap">
        {c.version}
        {behind && <span className="text-muted-foreground"> → {c.latest}</span>}
      </TableCell>
      <TableCell className="text-xs whitespace-nowrap text-muted-foreground tabular-nums">
        {age(iso(c.published_at), now)}
      </TableCell>
      <TableCell>
        <div className="flex items-center gap-1.5">
          <LicenseBadge c={c} />
          {finding && finding.severity !== "info" && (
            <ScaleIcon
              className={cn(
                "size-3.5",
                finding.severity === "error"
                  ? "text-destructive"
                  : "text-warning"
              )}
            />
          )}
        </div>
      </TableCell>
      <TableCell>
        {vulns.length > 0 ? (
          <div className="flex items-center gap-1.5">
            <SeverityBadge s={worst} />
            <span className="text-xs text-muted-foreground tabular-nums">
              {vulns.length} advisor{vulns.length === 1 ? "y" : "ies"}
              {c.used_as !== "runtime" &&
                ` · ${c.used_as === "dev" ? "dev only" : "prototypes only"}`}
            </span>
          </div>
        ) : (
          <span className="text-xs text-muted-foreground">
            {c.public ? (c.published_at ? "none known" : "—") : "private"}
          </span>
        )}
      </TableCell>
    </TableRow>
  )
}

function PackageSheet({
  purl,
  inv,
  onClose,
  now,
}: {
  purl: string | null
  inv: DepsInventory | null
  onClose: () => void
  now: number
}) {
  const c = inv?.components.find((x) => x.purl === purl) ?? null
  const { data } = useApi(
    () => (purl ? api.depsPackage(purl) : Promise.resolve(null)),
    [purl]
  )
  const detail = data && data.component.purl === purl ? data : null
  const findings =
    detail?.findings ?? inv?.findings.filter((f) => f.purl === purl) ?? []
  const releases = detail?.releases?.versions ?? []
  const idx = releases.findIndex((r) => r.version === c?.version)
  const reg = c ? registryUrl(c) : null

  return (
    <Sheet open={!!purl} onOpenChange={(o) => !o && onClose()}>
      <SheetContent className="w-full overflow-y-auto data-[side=right]:sm:max-w-xl">
        {c && (
          <>
            <SheetHeader>
              <SheetTitle className="flex flex-wrap items-baseline gap-2">
                <span className="text-base">{c.name}</span>
                <Mono className="text-muted-foreground">{c.version}</Mono>
              </SheetTitle>
              <SheetDescription className="flex flex-wrap items-center gap-1.5">
                <Badge variant="outline">{ECO_LABEL[c.ecosystem]}</Badge>
                {c.direct ? (
                  <Badge variant="outline">direct</Badge>
                ) : (
                  <Badge variant="secondary">transitive</Badge>
                )}
                {c.dev && <Badge variant="secondary">dev only</Badge>}
                {c.used_as === "prototype" && (
                  <Badge variant="secondary">
                    prototypes only: doesn&apos;t ship
                  </Badge>
                )}
                {!c.public && (
                  <Badge variant="secondary">
                    private source: not looked up
                  </Badge>
                )}
              </SheetDescription>
            </SheetHeader>

            <div className="flex flex-col gap-6 px-4 pb-6">
              {c.deprecated && (
                <div className="flex items-start gap-2 rounded-lg border border-warning/40 bg-warning/5 px-3 py-2 text-xs">
                  <TriangleAlertIcon className="mt-px size-3.5 shrink-0 text-warning" />
                  <span>
                    <span className="font-medium">
                      Deprecated by its authors.
                    </span>{" "}
                    {c.deprecated}
                  </span>
                </div>
              )}

              <section className="flex flex-col gap-2">
                <SectionTitle>Security</SectionTitle>
                {(c.vulns ?? []).length === 0 ? (
                  <p className="text-sm text-muted-foreground">
                    {c.public
                      ? c.published_at
                        ? "No known vulnerabilities affect this version (OSV)."
                        : "Not looked up yet."
                      : "Private package: not looked up."}
                  </p>
                ) : (
                  <div className="flex flex-col gap-2">
                    {(c.vulns ?? []).map((v) => (
                      <VulnCard key={v.id} v={v} />
                    ))}
                    <FixHint c={c} />
                  </div>
                )}
              </section>

              <section className="flex flex-col gap-2">
                <SectionTitle>License</SectionTitle>
                <div className="flex flex-wrap items-center gap-2 text-sm">
                  <LicenseBadge c={c} />
                  <span className="text-muted-foreground">
                    {CLASS_LABEL[c.license_class]}
                    {c.license_source && ` · from ${c.license_source}`}
                  </span>
                </div>
                <p className="text-xs text-muted-foreground">
                  {CLASS_HELP[c.license_class]}
                </p>
                {findings
                  .filter((f) => f.severity !== "info" || findings.length === 1)
                  .map((f) => (
                    <div
                      key={f.rule}
                      className={cn(
                        "rounded-lg border px-3 py-2 text-xs",
                        f.severity === "error"
                          ? "border-destructive/40 bg-destructive/5"
                          : f.severity === "warning"
                            ? "border-warning/40 bg-warning/5"
                            : ""
                      )}
                    >
                      <span className="font-medium capitalize">
                        {f.severity}:
                      </span>{" "}
                      {f.message}
                    </div>
                  ))}
              </section>

              <section className="flex flex-col gap-2">
                <SectionTitle>Releases</SectionTitle>
                <div className="grid grid-cols-2 gap-2 text-sm">
                  <div className="rounded-lg border px-3 py-2">
                    <div className="text-xs text-muted-foreground">You use</div>
                    <div className="font-mono">{c.version}</div>
                    <div className="text-xs text-muted-foreground">
                      {c.published_at
                        ? `${new Date(c.published_at).toLocaleDateString()} · ${age(iso(c.published_at), now)}`
                        : "—"}
                    </div>
                  </div>
                  <div className="rounded-lg border px-3 py-2">
                    <div className="text-xs text-muted-foreground">Latest</div>
                    <div className="font-mono">{c.latest ?? "—"}</div>
                    <div className="text-xs text-muted-foreground">
                      {c.latest === c.version
                        ? "you're on it"
                        : c.latest_published_at
                          ? `${new Date(c.latest_published_at).toLocaleDateString()}${idx > 0 ? ` · ${idx} release${idx === 1 ? "" : "s"} newer` : ""}`
                          : "—"}
                    </div>
                  </div>
                </div>
                {releases.length > 0 && (
                  <div className="max-h-56 overflow-y-auto rounded-lg border">
                    {releases.slice(0, Math.max(12, idx + 3)).map((r) => (
                      <div
                        key={r.version}
                        className={cn(
                          "flex items-center justify-between gap-2 border-b px-3 py-1 text-xs last:border-b-0",
                          r.version === c.version && "bg-muted"
                        )}
                      >
                        <span className="flex items-center gap-2 font-mono">
                          {r.version}
                          {r.version === c.version && (
                            <Badge
                              variant="outline"
                              className="h-4 px-1 text-[10px]"
                            >
                              yours
                            </Badge>
                          )}
                          {r.latest && (
                            <Badge className="h-4 px-1 text-[10px]">
                              latest
                            </Badge>
                          )}
                          {r.deprecated && (
                            <span className="text-warning">deprecated</span>
                          )}
                        </span>
                        <span className="text-muted-foreground tabular-nums">
                          {r.published_at
                            ? new Date(r.published_at).toLocaleDateString()
                            : ""}
                        </span>
                      </div>
                    ))}
                  </div>
                )}
                {detail?.releases && (
                  <p className="text-[11px] text-muted-foreground">
                    <HistoryIcon className="mr-1 inline size-3" />
                    {num(detail.releases.total)} releases in total
                  </p>
                )}
              </section>

              <section className="flex flex-col gap-2">
                <SectionTitle>Where it comes from</SectionTitle>
                <dl className="grid grid-cols-[8rem_1fr] gap-x-3 gap-y-1.5 text-xs">
                  <dt className="text-muted-foreground">Required by</dt>
                  <dd>
                    {c.required_by.length
                      ? c.required_by
                          .slice(0, 12)
                          .map((r) => (r === "(project)" ? "your project" : r))
                          .join(", ") +
                        (c.required_by.length > 12
                          ? ` and ${c.required_by.length - 12} more`
                          : "")
                      : "—"}
                  </dd>
                  <dt className="text-muted-foreground">Lockfiles</dt>
                  <dd className="font-mono break-all">
                    {c.lockfiles.join(", ")}
                  </dd>
                  {detail && detail.other_versions.length > 0 && (
                    <>
                      <dt className="text-muted-foreground">Also pinned at</dt>
                      <dd className="font-mono">
                        {detail.other_versions.join(", ")}
                      </dd>
                    </>
                  )}
                  <dt className="text-muted-foreground">Package URL</dt>
                  <dd className="flex items-center gap-1 font-mono break-all">
                    {c.purl}
                    <button
                      className="shrink-0 text-muted-foreground hover:text-foreground"
                      onClick={() =>
                        void navigator.clipboard
                          .writeText(c.purl)
                          .then(() => toast("Copied"))
                      }
                      aria-label="Copy package URL"
                    >
                      <CopyIcon className="size-3" />
                    </button>
                  </dd>
                  {c.hash && (
                    <>
                      <dt className="text-muted-foreground">{c.hash[0]}</dt>
                      <dd className="truncate font-mono" title={c.hash[1]}>
                        {c.hash[1]}
                      </dd>
                    </>
                  )}
                </dl>
                <div className="flex flex-wrap gap-2 pt-1">
                  {reg && (
                    <Button
                      variant="outline"
                      size="sm"
                      render={<a href={reg} target="_blank" rel="noreferrer" />}
                    >
                      Registry <ExternalLinkIcon />
                    </Button>
                  )}
                  {c.repo && (
                    <Button
                      variant="outline"
                      size="sm"
                      render={
                        <a href={c.repo} target="_blank" rel="noreferrer" />
                      }
                    >
                      Source <ExternalLinkIcon />
                    </Button>
                  )}
                </div>
              </section>
            </div>
          </>
        )}
      </SheetContent>
    </Sheet>
  )
}

function VulnCard({ v }: { v: DepVuln }) {
  const cve = v.aliases.find((a) => a.startsWith("CVE-"))
  return (
    <div className="flex flex-col gap-1 rounded-lg border px-3 py-2">
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <SeverityBadge s={v.severity} />
        <a
          href={v.url}
          target="_blank"
          rel="noreferrer"
          className="font-mono hover:underline"
        >
          {v.id}
        </a>
        {cve && <span className="font-mono text-muted-foreground">{cve}</span>}
        <span className="ml-auto text-muted-foreground">
          {v.fixed ? `fixed in ${v.fixed}` : "no fix listed"}
        </span>
      </div>
      {v.summary && (
        <p className="text-xs text-muted-foreground">{v.summary}</p>
      )}
    </div>
  )
}

/** The smallest upgrade that clears every listed advisory, when each one names a fix. */
function FixHint({ c }: { c: DepComponent }) {
  const vulns = c.vulns ?? []
  if (vulns.some((v) => !v.fixed)) return null
  const fixes = vulns.map((v) => v.fixed!)
  const cmp = (a: string, b: string) =>
    a.localeCompare(b, undefined, { numeric: true })
  const target = fixes.sort(cmp).at(-1)
  return (
    <p className="text-xs">
      Upgrading to <Mono className="font-medium">{target}</Mono> or later clears{" "}
      {vulns.length === 1 ? "it" : `all ${vulns.length}`}.
    </p>
  )
}
