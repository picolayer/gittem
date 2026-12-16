// Sample data for hosted internal apps, dashboards, reports and artifacts.

export type AppKind = "dashboard" | "app" | "report" | "artifact"
export type Visibility = "private" | "team" | "org"

export interface HostedApp {
  id: string
  name: string
  kind: AppKind
  description: string
  owner: string
  ownerKind: "human" | "agent"
  intent?: string
  repo: string
  visibility: Visibility
  connectors: string[]
  runsOn: string
  updated: string
  views: number
  /** Tiny preview: a few headline numbers shown on the detail card. */
  preview: {
    label: string
    value: string
    tone?: "success" | "warning" | "destructive"
  }[]
}

export const APPS: HostedApp[] = [
  {
    id: "refund-health",
    name: "Refund health",
    kind: "dashboard",
    description:
      "Refund volume, failure rate and time-to-refund by currency. Built while working on INT-142 and kept around.",
    owner: "claude-impl",
    ownerKind: "agent",
    intent: "INT-142",
    repo: "acme/api",
    visibility: "team",
    connectors: ["Postgres read replica", "Sentry"],
    runsOn: "mac-mini",
    updated: "12m ago",
    views: 284,
    preview: [
      { label: "Refunds today", value: "1,204" },
      { label: "Failure rate", value: "0.4%", tone: "success" },
      { label: "p95 time to refund", value: "3.1s" },
    ],
  },
  {
    id: "orders-checkout-latency",
    name: "Checkout latency explorer",
    kind: "dashboard",
    description:
      "p50/p95/p99 for orders::checkout split by plan and region, joined with deploys.",
    owner: "bench-bot",
    ownerKind: "agent",
    intent: "INT-148",
    repo: "acme/api",
    visibility: "org",
    connectors: ["Datadog", "gittem benchmarks"],
    runsOn: "cloud-1",
    updated: "1h ago",
    views: 1_032,
    preview: [
      { label: "p95 (main)", value: "182ms" },
      { label: "p95 (INT-148)", value: "197ms", tone: "warning" },
      { label: "Deploys today", value: "3" },
    ],
  },
  {
    id: "support-refund-tool",
    name: "Support refund console",
    kind: "app",
    description:
      "Small internal app for support to look up an order and issue a partial refund with an audit trail.",
    owner: "maria",
    ownerKind: "human",
    intent: "INT-142",
    repo: "acme/admin",
    visibility: "org",
    connectors: ["Postgres read replica", "Stripe (test mode)", "Linear"],
    runsOn: "cloud-1",
    updated: "yesterday",
    views: 3_418,
    preview: [
      { label: "Refunds issued (7d)", value: "212" },
      { label: "Needs approval", value: "4", tone: "warning" },
      { label: "Errors", value: "0", tone: "success" },
    ],
  },
  {
    id: "weekly-security-digest",
    name: "Weekly security report",
    kind: "report",
    description:
      "Open findings by SLA, reachable vulnerabilities and what agents fixed. Regenerated every Monday.",
    owner: "security-reviewer",
    ownerKind: "agent",
    repo: "acme/api",
    visibility: "team",
    connectors: ["gittem security", "Linear"],
    runsOn: "mac-mini",
    updated: "Mon",
    views: 96,
    preview: [
      { label: "Open high", value: "2", tone: "warning" },
      { label: "Fixed this week", value: "5", tone: "success" },
      { label: "SLA breaches", value: "0", tone: "success" },
    ],
  },
  {
    id: "int-133-postmortem",
    name: "INT-133 rollback write-up",
    kind: "artifact",
    description:
      "Timeline, error graph and the lesson recorded in memory (M-275). Linked from the intent.",
    owner: "dana",
    ownerKind: "human",
    intent: "INT-133",
    repo: "acme/api",
    visibility: "org",
    connectors: ["Sentry", "BetterStack"],
    runsOn: "hub (static)",
    updated: "Sun",
    views: 517,
    preview: [
      { label: "Users affected", value: "311", tone: "destructive" },
      { label: "Time to rollback", value: "6 min" },
      { label: "Lesson", value: "M-275" },
    ],
  },
  {
    id: "variant-compare-142",
    name: "INT-142 variants A/B/C",
    kind: "artifact",
    description:
      "Side-by-side of the three refund implementations: diff size, test results, bench numbers, reviewer notes.",
    owner: "claude-impl",
    ownerKind: "agent",
    intent: "INT-142",
    repo: "acme/api",
    visibility: "private",
    connectors: ["gittem benchmarks"],
    runsOn: "hub (static)",
    updated: "6m ago",
    views: 14,
    preview: [
      { label: "Variant A", value: "+42 −8" },
      { label: "Variant B", value: "+118 −31" },
      { label: "Picked", value: "A", tone: "success" },
    ],
  },
]
