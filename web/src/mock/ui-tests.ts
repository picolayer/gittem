/** Sample data for per-merge UI performance diffs and agent-generated Playwright tests. */

export interface PerfMetric {
  name: string
  unit: "ms" | "KB"
  budget: number
  before: number
  after: number
  /** Last ~20 merges on main, oldest first; the last point is this merge. */
  trend: number[]
}

export interface Merge {
  sha: string
  intent: string
  title: string
  at: string
  author: string
  verdict: "pass" | "regression" | "improved"
  summary: string
  metrics: PerfMetric[]
}

const t = (base: number, jitter: number, last: number) =>
  Array.from(
    { length: 19 },
    (_, i) =>
      Math.round(
        (base + Math.sin(i * 1.7) * jitter + (i % 3) * jitter * 0.3) * 10
      ) / 10
  ).concat(last)

export const MERGES: Merge[] = [
  {
    sha: "c41e9a2",
    intent: "INT-160",
    title: "Code graph: show call edges on hover",
    at: "today 10:14",
    author: "claude-impl",
    verdict: "regression",
    summary:
      "1 regression: open Graph tab +84 ms, over 100 ms budget, blocked merge",
    metrics: [
      {
        name: "navigate (worst of 20)",
        unit: "ms",
        budget: 100,
        before: 41,
        after: 43,
        trend: t(40, 3, 43),
      },
      {
        name: "⌘K filter",
        unit: "ms",
        budget: 100,
        before: 12,
        after: 12,
        trend: t(12, 1.5, 12),
      },
      {
        name: "symbol search keystroke",
        unit: "ms",
        budget: 100,
        before: 18,
        after: 19,
        trend: t(19, 2, 19),
      },
      {
        name: "open Graph tab",
        unit: "ms",
        budget: 100,
        before: 62,
        after: 146,
        trend: t(60, 5, 146),
      },
      {
        name: "first paint",
        unit: "ms",
        budget: 800,
        before: 412,
        after: 418,
        trend: t(420, 15, 418),
      },
      {
        name: "JS transferred",
        unit: "KB",
        budget: 450,
        before: 302,
        after: 331,
        trend: t(300, 6, 331),
      },
    ],
  },
  {
    sha: "9ab0d17",
    intent: "INT-148",
    title: "Order timeline in admin",
    at: "today 08:31",
    author: "codex-impl",
    verdict: "improved",
    summary:
      "No regressions · navigate −9 ms, JS −14 KB (lazy-loaded timeline)",
    metrics: [
      {
        name: "navigate (worst of 20)",
        unit: "ms",
        budget: 100,
        before: 50,
        after: 41,
        trend: t(48, 3, 41),
      },
      {
        name: "⌘K filter",
        unit: "ms",
        budget: 100,
        before: 12,
        after: 12,
        trend: t(12, 1.5, 12),
      },
      {
        name: "symbol search keystroke",
        unit: "ms",
        budget: 100,
        before: 19,
        after: 18,
        trend: t(19, 2, 18),
      },
      {
        name: "open Graph tab",
        unit: "ms",
        budget: 100,
        before: 63,
        after: 62,
        trend: t(62, 5, 62),
      },
      {
        name: "first paint",
        unit: "ms",
        budget: 800,
        before: 431,
        after: 412,
        trend: t(430, 15, 412),
      },
      {
        name: "JS transferred",
        unit: "KB",
        budget: 450,
        before: 316,
        after: 302,
        trend: t(312, 6, 302),
      },
    ],
  },
  {
    sha: "7e21c04",
    intent: "INT-139",
    title: "Rate-limit the public orders API",
    at: "Mon 16:02",
    author: "maria",
    verdict: "pass",
    summary: "No UI changes detected · all 6 interactions within noise (±3%)",
    metrics: [
      {
        name: "navigate (worst of 20)",
        unit: "ms",
        budget: 100,
        before: 49,
        after: 50,
        trend: t(49, 3, 50),
      },
      {
        name: "⌘K filter",
        unit: "ms",
        budget: 100,
        before: 12,
        after: 12,
        trend: t(12, 1.5, 12),
      },
      {
        name: "symbol search keystroke",
        unit: "ms",
        budget: 100,
        before: 19,
        after: 19,
        trend: t(19, 2, 19),
      },
      {
        name: "open Graph tab",
        unit: "ms",
        budget: 100,
        before: 63,
        after: 63,
        trend: t(62, 5, 63),
      },
      {
        name: "first paint",
        unit: "ms",
        budget: 800,
        before: 428,
        after: 431,
        trend: t(430, 15, 431),
      },
      {
        name: "JS transferred",
        unit: "KB",
        budget: 450,
        before: 316,
        after: 316,
        trend: t(314, 6, 316),
      },
    ],
  },
]

export type TestStatus = "pass" | "fail" | "flaky" | "running"

export interface UiTest {
  id: string
  name: string
  criterion: string
  status: TestStatus
  runs: string
  ms: number
  browsers: string
}

export const UI_TESTS: UiTest[] = [
  {
    id: "t1",
    name: "⌘K opens Jobs",
    criterion:
      "Given a hub with 2 nodes, when I press ⌘K and type job, then Enter opens Jobs",
    status: "pass",
    runs: "10/10",
    ms: 840,
    browsers: "chromium · webkit · firefox",
  },
  {
    id: "t2",
    name: "Refund two line items",
    criterion:
      "Given an order with 3 items, when I tick 2 and refund, then the total shows the refunded amount",
    status: "pass",
    runs: "10/10",
    ms: 2310,
    browsers: "chromium · webkit",
  },
  {
    id: "t3",
    name: "Refund over balance is blocked",
    criterion:
      "When the refund exceeds the refundable balance, then Refund is disabled with a reason",
    status: "pass",
    runs: "10/10",
    ms: 1520,
    browsers: "chromium · webkit",
  },
  {
    id: "t4",
    name: "Refund is idempotent",
    criterion:
      "When I double-click Refund, then exactly one refund is created (REF-4)",
    status: "flaky",
    runs: "9/10",
    ms: 1980,
    browsers: "chromium",
  },
  {
    id: "t5",
    name: "Refunded badge on order list",
    criterion: "After a partial refund, the order list shows a refunded badge",
    status: "pass",
    runs: "10/10",
    ms: 1210,
    browsers: "chromium · webkit · firefox",
  },
  {
    id: "t6",
    name: "Mobile refund flow",
    criterion:
      "On a 390px viewport, the refund flow fits without horizontal scroll",
    status: "pass",
    runs: "10/10",
    ms: 1760,
    browsers: "webkit (iPhone 15)",
  },
]

export const TEST_CODE = `// generated by test-writer from INT-142 · REF-1, REF-2
import { test, expect } from "@playwright/test"

test("refund two line items", async ({ page, fixtures }) => {
  const order = await fixtures.order({ items: 3, total: 84_00 })
  await page.goto(\`/orders/\${order.id}\`)

  await page.getByRole("checkbox", { name: /Blue mug/ }).check()
  await page.getByRole("checkbox", { name: /Tea towel/ }).check()
  await expect(page.getByTestId("refund-total")).toHaveText("€32.00")

  await page.getByRole("button", { name: "Refund selected" }).click()
  await expect(page.getByText("Refunded €32.00")).toBeVisible()
  await expect(page.getByRole("row", { name: /Blue mug/ })).toContainText("refunded")
})`

export const TRACE = [
  { action: "goto /orders/ord_8812", ms: 412, shot: "page" },
  { action: "check “Blue mug”", ms: 38, shot: "check1" },
  { action: "check “Tea towel”", ms: 31, shot: "check2" },
  { action: "expect refund-total = €32.00", ms: 12, shot: "total" },
  { action: "click “Refund selected”", ms: 204, shot: "submit" },
  { action: "expect “Refunded €32.00” visible", ms: 96, shot: "done" },
] as const

export const VERIFIED = [
  { check: "REF-1 refund line items", tests: "t2, t5", status: "pass" },
  { check: "REF-2 custom amount ≤ balance", tests: "t3", status: "pass" },
  {
    check: "REF-4 idempotent by request key",
    tests: "t4 (flaky 9/10)",
    status: "running",
  },
  { check: "Mobile layout", tests: "t6", status: "pass" },
] as const
