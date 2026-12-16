// Sample data for integrated benchmarking.

export interface BenchSuite {
  name: string
  tool: string
  command: string
  benches: number
  pinnedTo: string
  lastRun: string
  status: "pass" | "regression" | "running"
}

export const BENCH_SUITES: BenchSuite[] = [
  {
    name: "orders core",
    tool: "cargo bench · criterion",
    command: "cargo bench -p orders",
    benches: 24,
    pinnedTo: "bench-1 (dedicated)",
    lastRun: "8m ago",
    status: "regression",
  },
  {
    name: "payments core",
    tool: "cargo bench · criterion",
    command: "cargo bench -p payments",
    benches: 17,
    pinnedTo: "bench-1 (dedicated)",
    lastRun: "8m ago",
    status: "pass",
  },
  {
    name: "api load",
    tool: "k6",
    command: "k6 run load/checkout.js",
    benches: 6,
    pinnedTo: "cloud-1 → staging",
    lastRun: "1h ago",
    status: "pass",
  },
  {
    name: "gm CLI startup",
    tool: "hyperfine",
    command: "hyperfine 'gm status' 'gm code find refund'",
    benches: 4,
    pinnedTo: "mac-mini",
    lastRun: "2h ago",
    status: "pass",
  },
  {
    name: "admin UI",
    tool: "vitest bench",
    command: "pnpm --dir admin vitest bench",
    benches: 11,
    pinnedTo: "mac-mini",
    lastRun: "3h ago",
    status: "running",
  },
  {
    name: "pricing model",
    tool: "pytest-benchmark",
    command: "uv run pytest --benchmark-only",
    benches: 9,
    pinnedTo: "mac-mini",
    lastRun: "yesterday",
    status: "pass",
  },
  {
    name: "ingest worker",
    tool: "go test -bench",
    command: "go test -bench=. ./ingest/...",
    benches: 7,
    pinnedTo: "bench-1 (dedicated)",
    lastRun: "yesterday",
    status: "pass",
  },
]

export interface BenchResult {
  name: string
  suite: string
  metric: string
  unit: string
  main: number
  head: number
  /** Last commits on main, oldest first, then the intent head. */
  trend: number[]
  threshold: number
  intent?: string
  blocks?: boolean
}

export const BENCH_RESULTS: BenchResult[] = [
  {
    name: "orders::checkout",
    suite: "api load",
    metric: "p95",
    unit: "ms",
    main: 182,
    head: 197,
    trend: [176, 179, 181, 178, 183, 180, 182, 197],
    threshold: 5,
    intent: "INT-148",
    blocks: true,
  },
  {
    name: "orders::totals::compute",
    suite: "orders core",
    metric: "mean",
    unit: "µs",
    main: 41.2,
    head: 44.6,
    trend: [40.1, 40.8, 41.5, 40.9, 41.0, 41.3, 41.2, 44.6],
    threshold: 5,
    intent: "INT-148",
    blocks: true,
  },
  {
    name: "payments::refund::create",
    suite: "payments core",
    metric: "mean",
    unit: "µs",
    main: 88.4,
    head: 71.9,
    trend: [93.1, 91.4, 90.2, 89.8, 88.9, 88.1, 88.4, 71.9],
    threshold: 5,
    intent: "INT-142",
  },
  {
    name: "api::routes::orders::list",
    suite: "api load",
    metric: "p99",
    unit: "ms",
    main: 241,
    head: 238,
    trend: [252, 249, 247, 244, 240, 243, 241, 238],
    threshold: 8,
    intent: "INT-139",
  },
  {
    name: "gm status",
    suite: "gm CLI startup",
    metric: "mean",
    unit: "ms",
    main: 11.8,
    head: 11.9,
    trend: [14.2, 13.1, 12.6, 12.4, 12.0, 11.9, 11.8, 11.9],
    threshold: 10,
  },
  {
    name: "billing::invoice::render_pdf",
    suite: "orders core",
    metric: "mean",
    unit: "ms",
    main: 38.0,
    head: 38.3,
    trend: [61.2, 60.4, 39.1, 38.6, 38.2, 38.1, 38.0, 38.3],
    threshold: 5,
  },
]

export const BENCH_VARIANTS = {
  intent: "INT-142",
  bench: "payments::refund::create (mean, µs)",
  rows: [
    {
      variant: "A",
      author: "claude-impl",
      value: 71.9,
      alloc: "1.2 KB",
      note: "reuses orders::totals::refundable",
    },
    {
      variant: "B",
      author: "codex-impl",
      value: 79.4,
      alloc: "2.8 KB",
      note: "new decimal type; more allocations",
    },
    {
      variant: "C",
      author: "claude-impl",
      value: 102.6,
      alloc: "1.4 KB",
      note: "extra DB round trip per line item",
    },
  ],
  baseline: 88.4,
}

export const PERF_FIXES = [
  {
    id: "PF-12",
    agent: "bench-bot",
    target: "orders::checkout p95 +8.2%",
    cause:
      "INT-148 added a per-line-item tax lookup inside the loop (N+1 on tax_rates).",
    fix: "Batch the lookup with one query keyed by region; expected p95 back to ~180ms.",
    evidence: "Reproduced on bench-1, 5 runs, σ 1.3%",
    intent: "INT-148",
  },
  {
    id: "PF-11",
    agent: "bench-bot",
    target: "orders::totals::compute +8.3%",
    cause:
      "Decimal::from_str called for every line item; the value is constant per currency.",
    fix: "Hoist into a lazily initialised per-currency table.",
    evidence: "criterion: 44.6µs → 40.7µs on bench-1",
    intent: "INT-148",
  },
]

export const BENCH_HARDWARE = [
  {
    node: "bench-1",
    detail: "dedicated · 16 cores pinned, turbo off, no other jobs",
    use: "criterion, go bench",
  },
  {
    node: "mac-mini",
    detail: "M4 · runs benches only when idle > 5 min",
    use: "hyperfine, vitest, pytest",
  },
  { node: "cloud-1", detail: "load generator next to staging", use: "k6" },
]
