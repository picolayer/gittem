export const HEALTH = {
  score: 82,
  delta: +1,
  trend: [74, 75, 75, 77, 76, 78, 79, 79, 80, 81, 81, 82],
  ratchets: [
    {
      name: "Cyclomatic complexity (p95 fn)",
      value: "14",
      baseline: "≤ 15",
      status: "ok",
      delta: "-1",
    },
    {
      name: "Duplication",
      value: "2.8%",
      baseline: "≤ 3.0%",
      status: "ok",
      delta: "+0.2%",
    },
    {
      name: "Dead code",
      value: "41 symbols",
      baseline: "≤ 50",
      status: "ok",
      delta: "-6",
    },
    {
      name: "Test coverage (changed lines)",
      value: "86%",
      baseline: "≥ 80%",
      status: "ok",
      delta: "+3%",
    },
    {
      name: "Flaky tests",
      value: "3",
      baseline: "≤ 2",
      status: "breach",
      delta: "+1",
    },
    {
      name: "Files over 600 lines",
      value: "4",
      baseline: "≤ 4",
      status: "at limit",
      delta: "0",
    },
    {
      name: "Dependency cycles",
      value: "0",
      baseline: "0",
      status: "ok",
      delta: "0",
    },
    {
      name: "Doc coverage (public API)",
      value: "71%",
      baseline: "≥ 70%",
      status: "at limit",
      delta: "-1%",
    },
  ],
  hotspots: [
    {
      path: "crates/payments/src/refund.rs",
      churn: 38,
      complexity: 22,
      owner: "claude-impl",
    },
    {
      path: "crates/orders/src/checkout.rs",
      churn: 31,
      complexity: 19,
      owner: "codex-impl",
    },
    {
      path: "crates/api/src/routes/orders.rs",
      churn: 24,
      complexity: 12,
      owner: "maria",
    },
  ],
  duplicates: [
    {
      a: "payments::refund::compute_amount",
      b: "orders::totals::refundable",
      similarity: 87,
      note: "Agent was told live while writing; it chose to reuse in the next commit.",
    },
    {
      a: "api::routes::orders::parse_filters",
      b: "api::routes::invoices::parse_filters",
      similarity: 93,
      note: "Candidate for a shared query module.",
    },
  ],
}

export const CHANGE_FEED = [
  {
    who: "claude-impl",
    kind: "agent",
    what: "changed payments::refund::create (+42 −8)",
    intent: "INT-142",
    at: "6m",
  },
  {
    who: "codex-impl",
    kind: "agent",
    what: "merged token bucket middleware",
    intent: "INT-139",
    at: "1h",
  },
  {
    who: "maria",
    kind: "human",
    what: "accepted decision M-298 (refund currency)",
    intent: "INT-142",
    at: "yesterday",
  },
  {
    who: "deps-bot",
    kind: "agent",
    what: "auto-merged tokio 1.48 (low risk, full evidence)",
    intent: "INT-141",
    at: "yesterday",
  },
]

export const DIGEST = [
  "5 intents shipped, 2 auto-merged without humans (both low-risk, sampled: 0)",
  "Health 82 (+1). Flaky tests breached the ratchet: INT-145 is fixing it",
  "1 rollback this week (INT-133); lesson M-275 recorded",
  "security-reviewer blocked 1 issue before human review",
]

export type Severity = "critical" | "high" | "medium" | "low"

export const FINDINGS: {
  id: string
  tool: "Semgrep" | "OSV-Scanner" | "gitleaks" | "Trivy" | "ZAP"
  severity: Severity
  title: string
  location: string
  status: "open" | "fixing" | "fixed" | "waived"
  reachable?: boolean
  sla: string
  intent?: string
}[] = [
  {
    id: "SEC-88",
    tool: "Semgrep",
    severity: "high",
    title: "Refund amount trusted from client in PATCH /refunds/:id",
    location: "crates/api/src/routes/refunds.rs:61",
    status: "fixing",
    sla: "2d left",
    intent: "INT-142",
  },
  {
    id: "SEC-87",
    tool: "OSV-Scanner",
    severity: "high",
    title: "hyper 0.14.27: request smuggling (RUSTSEC-2026-0031)",
    location: "Cargo.lock",
    status: "open",
    reachable: true,
    sla: "5d left",
    intent: "INT-147",
  },
  {
    id: "SEC-85",
    tool: "OSV-Scanner",
    severity: "medium",
    title: "time 0.3.20: unsound localtime_r",
    location: "Cargo.lock",
    status: "open",
    reachable: false,
    sla: "30d left",
  },
  {
    id: "SEC-84",
    tool: "gitleaks",
    severity: "critical",
    title: "Stripe test key committed in fixtures",
    location: "crates/payments/tests/fixtures/stripe.json:3",
    status: "fixed",
    sla: "met",
    intent: "INT-140",
  },
  {
    id: "SEC-83",
    tool: "Trivy",
    severity: "medium",
    title: "Base image debian:12.4 has 3 fixable CVEs",
    location: "deploy/Dockerfile",
    status: "open",
    sla: "14d left",
  },
  {
    id: "SEC-80",
    tool: "ZAP",
    severity: "low",
    title: "Missing Content-Security-Policy on admin preview",
    location: "a-int-142.preview.acme.dev",
    status: "waived",
    sla: "—",
  },
]

export const SEC_POLICIES = [
  { name: "Critical: fix or block deploys within 24h", ok: true },
  { name: "High: 7-day SLA, reachable vulns first", ok: true },
  { name: "Secrets: block push, rotate automatically via 1Password", ok: true },
  { name: "Agents never receive long-lived credentials", ok: true },
  { name: "DAST on every preview environment", ok: false },
]
