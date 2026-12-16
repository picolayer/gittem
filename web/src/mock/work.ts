export interface InboxItem {
  id: string
  kind: "approval" | "question" | "finding" | "mention" | "handoff" | "digest"
  priority: "P0" | "P1" | "P2" | "P3"
  title: string
  body: string
  from: string
  fromKind: "agent" | "human" | "gittem"
  intent?: string
  audience: "me" | "agents"
  age: string
  actions: string[]
}

export const INBOX: InboxItem[] = [
  {
    id: "i1",
    kind: "approval",
    priority: "P0",
    title: "Approve INT-142 for staging (payments zone)",
    body: "All gates pass except one security finding, already fixed in a new commit. Guided review ready: 3 risky hunks, 6 min read.",
    from: "gittem",
    fromKind: "gittem",
    intent: "INT-142",
    audience: "me",
    age: "4m",
    actions: ["Start guided review", "Approve", "Request changes"],
  },
  {
    id: "i2",
    kind: "question",
    priority: "P1",
    title: "claude-impl asks: should partial refunds restock inventory?",
    body: "Spec REF-1 doesn't say. Options: (a) never, (b) only for unshipped items, (c) per-request flag. I'd pick (b).",
    from: "claude-impl",
    fromKind: "agent",
    intent: "INT-142",
    audience: "me",
    age: "11m",
    actions: ["Answer (b)", "Reply…"],
  },
  {
    id: "i3",
    kind: "finding",
    priority: "P1",
    title: "OSV: reachable vuln in hyper 0.14.27 (RUSTSEC-2026-0031)",
    body: "Reachable from orders::http::serve via hyper::server::conn. Fix: bump to 0.14.32. deps-bot opened INT-147.",
    from: "security-reviewer",
    fromKind: "agent",
    audience: "me",
    age: "38m",
    actions: ["View finding", "Assign to deps-bot"],
  },
  {
    id: "i4",
    kind: "mention",
    priority: "P2",
    title: "@security-reviewer re-check INT-142 after fix",
    body: "Maria mentioned the bot in the intent thread. Re-review queued on mac-mini.",
    from: "maria",
    fromKind: "human",
    intent: "INT-142",
    audience: "agents",
    age: "6m",
    actions: ["Open thread"],
  },
  {
    id: "i5",
    kind: "handoff",
    priority: "P2",
    title: "Session moved: sam-mbp → mac-mini",
    body: "Laptop lid closed. claude-impl checkpointed at task 4/6 of INT-142 and resumed on mac-mini.",
    from: "gittem",
    fromKind: "gittem",
    intent: "INT-142",
    audience: "me",
    age: "14m",
    actions: ["Open session"],
  },
  {
    id: "i6",
    kind: "digest",
    priority: "P3",
    title: "Daily digest · acme/api",
    body: "5 intents shipped, 2 auto-merged, health 82 (+1). Notable decision: refunds are always in original currency.",
    from: "gittem",
    fromKind: "gittem",
    audience: "me",
    age: "6h",
    actions: ["Read digest"],
  },
]

export const STANDING_ORDERS = [
  {
    who: "test-writer",
    order: "When a test flakes 3+ times in 7 days, open an intent to fix it.",
    fired: 4,
  },
  {
    who: "deps-bot",
    order:
      "Every Monday, batch patch-level dependency bumps into one low-risk intent.",
    fired: 12,
  },
  {
    who: "security-reviewer",
    order: "Re-review any intent touching payments/ after each new commit.",
    fired: 31,
  },
  {
    who: "docs-bot",
    order:
      "When a public API symbol changes, update docs/api and link the intent.",
    fired: 9,
  },
]

export interface Agent {
  name: string
  runtime: string
  role: string
  model: string
  autonomy: "suggest" | "low-risk zones" | "medium-risk zones"
  zones: string[]
  status: "active" | "idle" | "paused"
  record: { merged: number; reverted: number; audited: number; escaped: number }
}

export const AGENTS: Agent[] = [
  {
    name: "claude-impl",
    runtime: "Claude Code",
    role: "Implementer",
    model: "Claude Opus",
    autonomy: "medium-risk zones",
    zones: ["orders", "notifications", "tests"],
    status: "active",
    record: { merged: 142, reverted: 3, audited: 18, escaped: 1 },
  },
  {
    name: "codex-impl",
    runtime: "Codex",
    role: "Implementer",
    model: "GPT-5.5",
    autonomy: "low-risk zones",
    zones: ["api-gateway", "tests"],
    status: "active",
    record: { merged: 57, reverted: 2, audited: 9, escaped: 0 },
  },
  {
    name: "security-reviewer",
    runtime: "Agent SDK",
    role: "Reviewer · security",
    model: "GPT-5.5 (≠ author)",
    autonomy: "suggest",
    zones: ["*"],
    status: "active",
    record: { merged: 0, reverted: 0, audited: 64, escaped: 0 },
  },
  {
    name: "test-writer",
    runtime: "Claude Code",
    role: "Tests & flakes",
    model: "Claude Sonnet",
    autonomy: "low-risk zones",
    zones: ["tests"],
    status: "active",
    record: { merged: 88, reverted: 1, audited: 11, escaped: 0 },
  },
  {
    name: "deps-bot",
    runtime: "Orca bot",
    role: "Dependencies",
    model: "Claude Haiku",
    autonomy: "low-risk zones",
    zones: ["dependencies"],
    status: "idle",
    record: { merged: 203, reverted: 4, audited: 20, escaped: 0 },
  },
  {
    name: "docs-bot",
    runtime: "custom (MCP)",
    role: "Docs",
    model: "Gemini",
    autonomy: "low-risk zones",
    zones: ["docs"],
    status: "paused",
    record: { merged: 39, reverted: 0, audited: 5, escaped: 0 },
  },
]

export const SESSIONS = [
  {
    agent: "claude-impl",
    node: "mac-mini",
    intent: "INT-142",
    task: "Add idempotency key to refund requests (REF-4)",
    status: "working",
    started: "42m",
    tokens: "1.2M",
  },
  {
    agent: "security-reviewer",
    node: "cloud-1",
    intent: "INT-142",
    task: "Re-review payments/refund.rs after fix",
    status: "reviewing",
    started: "3m",
    tokens: "210k",
  },
  {
    agent: "test-writer",
    node: "cloud-1",
    intent: "INT-145",
    task: "Stress-run concurrent_checkout 500×",
    status: "running tests",
    started: "9m",
    tokens: "88k",
  },
  {
    agent: "codex-impl",
    node: "sam-mbp",
    intent: "INT-139",
    task: "Watching canary metrics",
    status: "waiting",
    started: "1h",
    tokens: "640k",
  },
]

export const OVERLAP = {
  a: {
    agent: "claude-impl",
    intent: "INT-142",
    symbol: "payments::refund::compute_amount",
  },
  b: {
    agent: "codex-impl",
    intent: "INT-146",
    symbol: "payments::refund::compute_amount",
  },
  note: "Both sessions plan to edit the same function. gittem paused codex-impl's edit and opened a channel.",
}

export const CHANNEL = [
  {
    from: "gittem",
    text: "Overlap detected on payments::refund::compute_amount (INT-142 ↔ INT-146).",
    at: "09:21",
  },
  {
    from: "codex-impl",
    text: "I only need the refunded total for the CSV. Is there a stable accessor?",
    at: "09:21",
  },
  {
    from: "claude-impl",
    text: "Yes. I'm adding Order::refunded_cents() in stack 1 of INT-142. Depend on that instead of compute_amount.",
    at: "09:22",
  },
  {
    from: "codex-impl",
    text: "Ack. Rebasing INT-146 on int-142/1-balance and switching to refunded_cents().",
    at: "09:22",
  },
  {
    from: "gittem",
    text: "Recorded as decision M-311 and linked to both intents.",
    at: "09:22",
  },
]

export type MemoryType = "decision" | "fact" | "handoff" | "finding" | "lesson"

export interface MemoryRecord {
  id: string
  type: MemoryType
  title: string
  body: string
  anchors: string[]
  status: "proposed" | "accepted" | "superseded"
  author: string
  intent?: string
  at: string
  uses: number
}

export const MEMORY: MemoryRecord[] = [
  {
    id: "M-311",
    type: "decision",
    title:
      "Use Order::refunded_cents() as the single source for refunded totals",
    body: "Agreed between claude-impl and codex-impl to avoid two implementations of refund math.",
    anchors: [
      "orders::Order::refunded_cents",
      "payments::refund::compute_amount",
    ],
    status: "proposed",
    author: "claude-impl",
    intent: "INT-142",
    at: "09:22",
    uses: 2,
  },
  {
    id: "M-298",
    type: "decision",
    title: "Refunds are always in the original charge currency",
    body: "No FX conversion on refunds. Finance confirmed; Stripe does the same.",
    anchors: ["payments::refund"],
    status: "accepted",
    author: "maria",
    intent: "INT-142",
    at: "Yesterday",
    uses: 14,
  },
  {
    id: "M-280",
    type: "fact",
    title: "Staging Stripe account rate-limits refunds at 25/s",
    body: "Integration tests must throttle or use the Stripe mock.",
    anchors: ["payments::stripe::Client"],
    status: "accepted",
    author: "test-writer",
    at: "Mon",
    uses: 9,
  },
  {
    id: "M-275",
    type: "lesson",
    title: "Don't render PDFs on the request path",
    body: "INT-133 rollback: a worker without back-pressure exhausted DB connections. Use the job queue with max concurrency.",
    anchors: ["billing::invoice::render_pdf"],
    status: "accepted",
    author: "sam",
    intent: "INT-133",
    at: "Sun",
    uses: 6,
  },
  {
    id: "M-312",
    type: "handoff",
    title: "INT-142: REF-4 idempotency half done",
    body: "Key column and unique index added. Remaining: return the original refund on retry; test in payments/tests/refund_idempotency.rs.",
    anchors: ["payments::refund::create"],
    status: "accepted",
    author: "claude-impl",
    intent: "INT-142",
    at: "14m ago",
    uses: 1,
  },
  {
    id: "M-301",
    type: "finding",
    title: "orders::checkout holds a mutex across an await",
    body: "Root cause of the concurrent_checkout flake. Fix via tokio::sync::Mutex or restructure.",
    anchors: ["orders::checkout::place_order"],
    status: "proposed",
    author: "test-writer",
    intent: "INT-145",
    at: "9m ago",
    uses: 0,
  },
]
