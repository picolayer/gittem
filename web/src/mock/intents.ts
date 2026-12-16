export type IntentState =
  | "proposed"
  | "specced"
  | "building"
  | "in review"
  | "approved"
  | "shipping"
  | "shipped"
  | "verified"
  | "rolled back"

export const LIFECYCLE: IntentState[] = [
  "proposed",
  "specced",
  "building",
  "in review",
  "approved",
  "shipping",
  "shipped",
  "verified",
]

export type Risk = "low" | "medium" | "high"
export type CheckStatus = "pass" | "fail" | "running" | "pending" | "waived"

export interface Intent {
  id: string
  title: string
  goal: string
  source: {
    kind: "linear" | "slack" | "human" | "agent" | "playbook"
    ref: string
  }
  state: IntentState
  risk: Risk
  zone: string
  owner: string
  agents: string[]
  repos: string[]
  spec: {
    system: string
    items: { id: string; text: string; met: boolean | null }[]
  }
  stacks: {
    title: string
    branch: string
    add: number
    del: number
    status: "merged" | "open" | "draft"
    pr?: string
  }[]
  variants: {
    key: string
    title: string
    preview: string
    votes: number
    picked?: boolean
    note: string
  }[]
  evidence: { name: string; status: CheckStatus; detail: string }[]
  review: {
    layer: string
    status: CheckStatus
    who: string
    detail: string
    at: string
  }[]
  delivery: { env: string; status: string; at: string }[]
  updated: string
}

export const INTENTS: Intent[] = [
  {
    id: "INT-142",
    title: "Partial refunds for orders",
    goal: "Support refunding part of an order (single line items or a custom amount) from the admin and the API, with the ledger staying balanced.",
    source: { kind: "linear", ref: "ACME-881" },
    state: "in review",
    risk: "high",
    zone: "payments",
    owner: "maria",
    agents: ["claude-impl", "test-writer", "security-reviewer"],
    repos: ["acme/api", "acme/admin"],
    spec: {
      system: "AEL",
      items: [
        {
          id: "REF-1",
          text: "Refund one or more line items; amount derived from line totals incl. tax",
          met: true,
        },
        {
          id: "REF-2",
          text: "Refund a custom amount ≤ remaining refundable balance",
          met: true,
        },
        {
          id: "REF-3",
          text: "Ledger entries balance to zero per refund",
          met: true,
        },
        { id: "REF-4", text: "Idempotent by refund request key", met: null },
      ],
    },
    stacks: [
      {
        title: "orders: model refundable balance",
        branch: "int-142/1-balance",
        add: 214,
        del: 38,
        status: "open",
        pr: "#1287",
      },
      {
        title: "payments: partial refund via Stripe",
        branch: "int-142/2-stripe",
        add: 342,
        del: 61,
        status: "open",
        pr: "#1288",
      },
      {
        title: "admin: refund line items UI",
        branch: "int-142/3-admin",
        add: 489,
        del: 120,
        status: "draft",
        pr: "acme/admin#402",
      },
    ],
    variants: [
      {
        key: "A",
        title: "Line-item checkboxes",
        preview: "a-int-142.preview.acme.dev",
        votes: 3,
        picked: true,
        note: "Fastest for support agents",
      },
      {
        key: "B",
        title: "Amount slider + reason",
        preview: "b-int-142.preview.acme.dev",
        votes: 1,
        note: "Flexible, more error-prone",
      },
      {
        key: "C",
        title: "Guided refund wizard",
        preview: "c-int-142.preview.acme.dev",
        votes: 0,
        note: "Best audit trail, slower",
      },
    ],
    evidence: [
      {
        name: "Affected tests (unit · 214)",
        status: "pass",
        detail: "orders, payments · 38s on mac-mini (cache 91%)",
      },
      {
        name: "Integration: refund ledger",
        status: "pass",
        detail: "12 scenarios against Neon branch int-142",
      },
      {
        name: "E2E: admin refund flow",
        status: "running",
        detail: "Playwright on preview A",
      },
      {
        name: "Spec check (AEL)",
        status: "pass",
        detail: "3/4 items met, REF-4 pending test",
      },
      {
        name: "Mutation score",
        status: "pass",
        detail: "78% on changed lines (ratchet 70%)",
      },
    ],
    review: [
      {
        layer: "Deterministic gates",
        status: "pass",
        who: "gittem",
        detail: "structure, types, lint, affected tests, licenses, secrets",
        at: "09:12",
      },
      {
        layer: "Intent conformance",
        status: "pass",
        who: "conformance-reviewer",
        detail: "No unrequested changes. Flagged: REF-4 has no test yet.",
        at: "09:14",
      },
      {
        layer: "Security reviewer",
        status: "fail",
        who: "security-reviewer (GPT-5.5)",
        detail:
          "Refund amount not re-validated server-side in PATCH /refunds/:id",
        at: "09:16",
      },
      {
        layer: "Data migrations",
        status: "pass",
        who: "migration-reviewer",
        detail: "Additive column refunded_cents; backfill is online-safe",
        at: "09:16",
      },
      {
        layer: "Human review",
        status: "pending",
        who: "maria (payments owner)",
        detail: "Required: payments is a high-risk zone",
        at: "—",
      },
    ],
    delivery: [
      { env: "preview A/B/C", status: "live", at: "09:05" },
      { env: "staging", status: "waiting for approval", at: "—" },
      { env: "production", status: "—", at: "—" },
    ],
    updated: "4m ago",
  },
  {
    id: "INT-139",
    title: "Rate-limit the public orders API",
    goal: "Per-key token bucket on /v1/orders with 429 + Retry-After, configurable per plan.",
    source: { kind: "slack", ref: "#incidents · thread from Sam" },
    state: "shipping",
    risk: "medium",
    zone: "api-gateway",
    owner: "sam",
    agents: ["codex-impl", "perf-reviewer"],
    repos: ["acme/api"],
    spec: {
      system: "AEL",
      items: [
        {
          id: "RL-1",
          text: "429 with Retry-After when bucket empty",
          met: true,
        },
        { id: "RL-2", text: "Limits per plan from config", met: true },
      ],
    },
    stacks: [
      {
        title: "gateway: token bucket middleware",
        branch: "int-139/1-bucket",
        add: 188,
        del: 12,
        status: "merged",
        pr: "#1279",
      },
    ],
    variants: [],
    evidence: [
      { name: "Affected tests", status: "pass", detail: "41 tests · 9s" },
      {
        name: "Load test (k6)",
        status: "pass",
        detail: "p99 +0.4ms at 2k rps",
      },
    ],
    review: [
      {
        layer: "Deterministic gates",
        status: "pass",
        who: "gittem",
        detail: "all gates green",
        at: "Yesterday",
      },
      {
        layer: "Intent conformance",
        status: "pass",
        who: "conformance-reviewer",
        detail: "Matches spec",
        at: "Yesterday",
      },
      {
        layer: "Performance reviewer",
        status: "pass",
        who: "perf-reviewer",
        detail: "No hot-path allocation added",
        at: "Yesterday",
      },
      {
        layer: "Human review",
        status: "waived",
        who: "auto",
        detail: "medium zone · full evidence · sampled for audit: no",
        at: "Yesterday",
      },
    ],
    delivery: [
      { env: "staging", status: "healthy", at: "08:40" },
      { env: "production", status: "canary 25%", at: "09:20" },
    ],
    updated: "12m ago",
  },
  {
    id: "INT-145",
    title: "Fix flaky test orders::tests::concurrent_checkout",
    goal: "Make concurrent_checkout deterministic; it failed 7 of the last 200 runs.",
    source: { kind: "playbook", ref: "flaky-test-sweeper" },
    state: "building",
    risk: "low",
    zone: "tests",
    owner: "test-writer",
    agents: ["test-writer"],
    repos: ["acme/api"],
    spec: {
      system: "default",
      items: [
        { id: "F-1", text: "Passes 500/500 runs on 3 node kinds", met: null },
      ],
    },
    stacks: [
      {
        title: "orders: use a seeded clock in checkout tests",
        branch: "int-145/1-clock",
        add: 46,
        del: 19,
        status: "draft",
      },
    ],
    variants: [],
    evidence: [
      {
        name: "Stress run 500×",
        status: "running",
        detail: "on cloud-1 · 212/500",
      },
    ],
    review: [
      {
        layer: "Deterministic gates",
        status: "running",
        who: "gittem",
        detail: "running",
        at: "now",
      },
    ],
    delivery: [],
    updated: "just now",
  },
  {
    id: "INT-141",
    title: "Upgrade tokio to 1.48 across services",
    goal: "Bump tokio and fix breaking changes in orders, payments and notifier.",
    source: { kind: "agent", ref: "deps-bot" },
    state: "approved",
    risk: "low",
    zone: "dependencies",
    owner: "deps-bot",
    agents: ["deps-bot"],
    repos: ["acme/api", "acme/notifier"],
    spec: { system: "default", items: [] },
    stacks: [
      {
        title: "deps: tokio 1.48",
        branch: "int-141/1-tokio",
        add: 22,
        del: 22,
        status: "open",
        pr: "#1284",
      },
    ],
    variants: [],
    evidence: [
      {
        name: "Full test suite",
        status: "pass",
        detail: "1,204 tests · cache 96%",
      },
    ],
    review: [
      {
        layer: "Deterministic gates",
        status: "pass",
        who: "gittem",
        detail: "green",
        at: "08:02",
      },
    ],
    delivery: [],
    updated: "1h ago",
  },
  {
    id: "INT-137",
    title: "Order confirmation email redesign",
    goal: "New transactional email template with itemized totals and dark-mode support.",
    source: { kind: "linear", ref: "ACME-862" },
    state: "verified",
    risk: "low",
    zone: "notifications",
    owner: "jun",
    agents: ["claude-impl"],
    repos: ["acme/notifier"],
    spec: { system: "AEL", items: [] },
    stacks: [
      {
        title: "notifier: mjml template v2",
        branch: "int-137/1-email",
        add: 302,
        del: 140,
        status: "merged",
        pr: "#1270",
      },
    ],
    variants: [],
    evidence: [
      {
        name: "Visual diff",
        status: "pass",
        detail: "14 clients via Email on Acid",
      },
    ],
    review: [
      {
        layer: "Human review",
        status: "pass",
        who: "jun",
        detail: "approved variant B",
        at: "Mon",
      },
    ],
    delivery: [
      { env: "production", status: "verified · 0 errors in 48h", at: "Mon" },
    ],
    updated: "2d ago",
  },
  {
    id: "INT-146",
    title: "Export orders as CSV for finance",
    goal: "Finance wants a monthly CSV export of orders with refunds and fees.",
    source: { kind: "slack", ref: "#finance · from Priya" },
    state: "proposed",
    risk: "medium",
    zone: "orders",
    owner: "—",
    agents: [],
    repos: ["acme/api"],
    spec: { system: "AEL", items: [] },
    stacks: [],
    variants: [],
    evidence: [],
    review: [],
    delivery: [],
    updated: "20m ago",
  },
  {
    id: "INT-133",
    title: "Move invoices PDF rendering to a worker",
    goal: "Render invoice PDFs off the request path.",
    source: { kind: "human", ref: "sam" },
    state: "rolled back",
    risk: "medium",
    zone: "billing",
    owner: "sam",
    agents: ["claude-impl"],
    repos: ["acme/api"],
    spec: { system: "AEL", items: [] },
    stacks: [
      {
        title: "billing: invoice worker",
        branch: "int-133/1-worker",
        add: 410,
        del: 95,
        status: "merged",
        pr: "#1261",
      },
    ],
    variants: [],
    evidence: [],
    review: [],
    delivery: [
      {
        env: "production",
        status: "auto-rolled back: error rate 4.1% > 1%",
        at: "Sun",
      },
    ],
    updated: "3d ago",
  },
]
