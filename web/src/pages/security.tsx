import { Link } from "react-router"
import {
  CheckCircle2Icon,
  CircleIcon,
  ScanSearchIcon,
  ShieldCheckIcon,
} from "lucide-react"

import { Pill } from "@/components/app/mock-ui"
import { Mono, Page, PageHeader, Stat } from "@/components/app/page"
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
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table"
import { cn } from "@/lib/utils"
import { FINDINGS, SEC_POLICIES, type Severity } from "@/mock/quality"

const SEV_CLS: Record<Severity, string> = {
  critical: "bg-destructive text-white",
  high: "bg-destructive/15 text-destructive",
  medium: "bg-warning/15 text-warning",
  low: "bg-muted text-muted-foreground",
}

export function SecurityPage() {
  const open = FINDINGS.filter(
    (f) => f.status === "open" || f.status === "fixing"
  )
  return (
    <Page>
      <PageHeader
        icon={ShieldCheckIcon}
        title="Security"
        badge={<PreviewBadge />}
        description="Static and dynamic analysis out of the box, zero config. Findings are unified, deduplicated, checked for reachability, and fixed by agents within SLAs."
        actions={
          <SoonButton feature="Run all scanners" variant="default">
            <ScanSearchIcon /> Scan now
          </SoonButton>
        }
      />
      <PreviewBanner stage={1}>
        Scanners run as jobs on your nodes in stage 1; results gate intents in
        stage 2.
      </PreviewBanner>
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Stat
          label="Open findings"
          value={open.length}
          hint="2 high · 2 medium"
          tone="warning"
        />
        <Stat
          label="Reachable vulns"
          value={FINDINGS.filter((f) => f.reachable).length}
          hint="of 2 dependency findings"
          tone="destructive"
        />
        <Stat
          label="Fixed by agents (30d)"
          value="23"
          hint="median 6h to fix"
          tone="success"
        />
        <Stat
          label="SLA compliance"
          value="100%"
          hint="no breaches this quarter"
          tone="success"
        />
      </div>
      <div className="grid gap-6 xl:grid-cols-[1fr_360px]">
        <Card className="py-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="pl-4">Severity</TableHead>
                <TableHead>Finding</TableHead>
                <TableHead>Tool</TableHead>
                <TableHead>Status</TableHead>
                <TableHead className="pr-4 text-right">SLA</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {FINDINGS.map((f) => (
                <TableRow key={f.id}>
                  <TableCell className="pl-4">
                    <span
                      className={cn(
                        "rounded px-1.5 py-0.5 text-[11px] font-semibold uppercase",
                        SEV_CLS[f.severity]
                      )}
                    >
                      {f.severity}
                    </span>
                  </TableCell>
                  <TableCell className="max-w-[420px]">
                    <div className="truncate font-medium">{f.title}</div>
                    <div className="flex items-center gap-2 text-xs text-muted-foreground">
                      <Mono className="truncate">{f.location}</Mono>
                      {f.reachable !== undefined && (
                        <Pill
                          className={
                            f.reachable
                              ? "border-destructive/30 text-destructive"
                              : ""
                          }
                        >
                          {f.reachable ? "reachable" : "not reachable"}
                        </Pill>
                      )}
                      {f.intent && (
                        <Link
                          to={`/intents/${f.intent}`}
                          className="font-mono text-primary"
                        >
                          {f.intent}
                        </Link>
                      )}
                    </div>
                  </TableCell>
                  <TableCell className="text-xs">{f.tool}</TableCell>
                  <TableCell>
                    <Pill
                      className={cn(
                        f.status === "fixed" && "text-success",
                        f.status === "fixing" && "text-info"
                      )}
                    >
                      {f.status}
                    </Pill>
                  </TableCell>
                  <TableCell className="pr-4 text-right text-xs text-muted-foreground">
                    {f.sla}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </Card>
        <div className="flex flex-col gap-4">
          <Card>
            <CardHeader>
              <CardTitle>Policies & SLAs</CardTitle>
              <CardDescription>From .gittem/policy.yaml</CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-2">
              {SEC_POLICIES.map((p) => (
                <div key={p.name} className="flex items-start gap-2 text-sm">
                  {p.ok ? (
                    <CheckCircle2Icon className="mt-0.5 size-4 shrink-0 text-success" />
                  ) : (
                    <CircleIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                  )}
                  <span className={cn(!p.ok && "text-muted-foreground")}>
                    {p.name}
                  </span>
                </div>
              ))}
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle>Scanners</CardTitle>
            </CardHeader>
            <CardContent className="grid grid-cols-2 gap-2 text-sm">
              {[
                ["Semgrep", "SAST"],
                ["OSV-Scanner", "deps + reachability"],
                ["gitleaks", "secrets"],
                ["Trivy", "images, IaC"],
                ["OWASP ZAP", "DAST on previews"],
                ["cargo-fuzz", "fuzzing"],
              ].map(([n, d]) => (
                <div key={n} className="rounded-lg border px-2.5 py-1.5">
                  <div className="font-medium">{n}</div>
                  <div className="text-xs text-muted-foreground">{d}</div>
                </div>
              ))}
            </CardContent>
          </Card>
        </div>
      </div>
    </Page>
  )
}
