export interface EnvStage {
  name: string
  branch: string
  target: string
  data: string
  head: string
  intents: { id: string; title: string }[]
  health: "healthy" | "soaking" | "degraded"
}

export const ENV_CHAIN: EnvStage[] = [
  {
    name: "develop",
    branch: "develop",
    target: "Fly.io · dev",
    data: "Neon br-develop (seeded)",
    head: "c41e9a2",
    intents: [
      { id: "INT-142", title: "Partial refunds for orders" },
      { id: "INT-145", title: "Fix concurrent checkout flake" },
      { id: "INT-148", title: "Order timeline in admin" },
      { id: "INT-151", title: "Drop orders.legacy_ref" },
      { id: "INT-153", title: "Refund events v2" },
    ],
    health: "healthy",
  },
  {
    name: "staging",
    branch: "staging",
    target: "Fly.io · staging",
    data: "Neon br-staging (masked prod)",
    head: "9ab0d17",
    intents: [
      { id: "INT-139", title: "Rate-limit the public orders API" },
      { id: "INT-140", title: "Admin search by email" },
    ],
    health: "soaking",
  },
  {
    name: "production",
    branch: "main",
    target: "Fly.io · prod (3 regions)",
    data: "Postgres prod",
    head: "7e21c04",
    intents: [{ id: "INT-137", title: "Email redesign" }],
    health: "healthy",
  },
]

export const WAITING = [
  {
    id: "INT-142",
    title: "Partial refunds for orders",
    commits: 7,
    risk: "high",
    checks: "all green on develop",
    age: "2d",
  },
  {
    id: "INT-145",
    title: "Fix concurrent checkout flake",
    commits: 2,
    risk: "low",
    checks: "all green on develop",
    age: "1d",
  },
  {
    id: "INT-148",
    title: "Order timeline in admin",
    commits: 4,
    risk: "medium",
    checks: "visual diff approved",
    age: "6h",
  },
  {
    id: "INT-151",
    title: "Drop orders.legacy_ref",
    commits: 1,
    risk: "high",
    checks: "blocked: breaking contract",
    age: "3h",
    blocked: true,
  },
] as const

export const GATES = [
  {
    name: "Approvals",
    detail: "1 human for payments zone (maria)",
    status: "pending",
  },
  {
    name: "Soak time",
    detail: "staging must run 24h before production · 17h elapsed",
    status: "running",
  },
  {
    name: "SLO",
    detail: "error rate < 1% · p99 < 300ms on staging (now 0.2% · 188ms)",
    status: "pass",
  },
  {
    name: "Target checks",
    detail: "staging e2e + API contract tests rerun after promotion",
    status: "pass",
  },
] as const

export const HOTFIX = {
  id: "INT-154",
  title: "Hotfix: webhook signature check on retries",
  on: "production",
  commit: "e5b9f31",
  backports: [
    { env: "staging", status: "merged", detail: "cherry-picked cleanly" },
    {
      env: "develop",
      status: "proposed",
      detail: "conflict in webhooks/verify.rs, agent resolved, awaiting review",
    },
  ],
}

export const RESET = {
  branch: "develop",
  from: "main",
  every: "2 weeks",
  next: "Dec 28",
  lost: [
    {
      id: "INT-151",
      title: "Drop orders.legacy_ref",
      note: "not promoted · 1 commit",
    },
    {
      id: "INT-153",
      title: "Refund events v2",
      note: "not promoted · 3 commits",
    },
  ],
}

export type FlagProvider = "OpenFeature" | "LaunchDarkly" | "gittem"

export const FLAGS = [
  {
    key: "partial-refunds",
    intent: "INT-142",
    provider: "LaunchDarkly" as FlagProvider,
    rollout: 10,
    stage: "team → 1% → 10% → 50% → 100%",
    guard: "advancing",
    detail: "next step to 50% in 4h if error rate < 1%",
  },
  {
    key: "orders-rate-limit",
    intent: "INT-139",
    provider: "gittem" as FlagProvider,
    rollout: 25,
    stage: "canary 25%",
    guard: "watching",
    detail: "p99 142ms · error 0.08%",
  },
  {
    key: "admin-order-timeline",
    intent: "INT-148",
    provider: "OpenFeature" as FlagProvider,
    rollout: 0,
    stage: "team only",
    guard: "held",
    detail: "waiting for promotion to staging",
  },
  {
    key: "invoice-worker-v2",
    intent: "INT-133",
    provider: "gittem" as FlagProvider,
    rollout: 0,
    stage: "rolled back",
    guard: "rolled back",
    detail: "auto-rollback Sun 11:14: error rate 4.1% > 1%",
  },
]

export const STALE_FLAGS = [
  {
    key: "new-email-templates",
    detail: "100% for 41 days · 3 call sites in notifications",
    action: "Open cleanup intent",
  },
  {
    key: "legacy-checkout",
    detail: "0% for 90 days · dead branch in orders::checkout (212 lines)",
    action: "Open cleanup intent",
  },
]
