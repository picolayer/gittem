import { expect, type Page } from "@playwright/test"
import fs from "node:fs"
import path from "node:path"
import { RESULTS, THROTTLE } from "./env"

/**
 * Budgets, in ms, for how an interaction should feel.
 * - instant: under one or two frames' worth of work; feels like direct manipulation.
 * - fast: well under the ~100 ms where people start to notice a delay.
 * - responsive: a short network round trip to the local hub plus rendering.
 */
export const BUDGET = {
  instant: 50,
  fast: 100,
  responsive: 200,
  /** Event Timing duration (input delay + handlers + next paint). Chrome calls < 200 ms "good" INP. */
  inp: 100,
}

/** Records a measurement against its budget, scaled for CPU throttling, and soft-asserts it. */
export function record(name: string, value: number, budget: number, unit = "ms", scale = true) {
  const b = scale ? budget * THROTTLE : budget
  fs.mkdirSync(RESULTS, { recursive: true })
  fs.appendFileSync(path.join(RESULTS, "metrics.jsonl"), JSON.stringify({ name, value, budget: b, unit }) + "\n")
  expect.soft(value, `${name}: ${value.toFixed(1)} ${unit} (budget ${b} ${unit})`).toBeLessThanOrEqual(b)
}

/**
 * Collects Event Timing, long tasks, layout shifts and paint entries from the start of every
 * document. Must run before the page loads (it is an init script).
 */
export const OBSERVERS = () => {
  const w = window as unknown as Record<string, unknown>
  const perf = { events: [] as { name: string; start: number; duration: number }[], longtasks: [] as { start: number; duration: number }[], cls: 0, lcp: 0, t0: 0 }
  w.__perf = perf
  const observe = (type: string, cb: (e: PerformanceEntry) => void, extra: Record<string, unknown> = {}) => {
    try {
      new PerformanceObserver((list) => list.getEntries().forEach(cb)).observe({ type, buffered: true, ...extra })
    } catch {
      /* not supported */
    }
  }
  observe("event", (e) => perf.events.push({ name: e.name, start: e.startTime, duration: e.duration }), { durationThreshold: 16 })
  observe("longtask", (e) => perf.longtasks.push({ start: e.startTime, duration: e.duration }))
  observe("layout-shift", (e) => {
    const ls = e as PerformanceEntry & { value: number; hadRecentInput: boolean }
    if (!ls.hadRecentInput) perf.cls += ls.value
  })
  observe("largest-contentful-paint", (e) => (perf.lcp = e.startTime))
}

/** Slows the CPU down when PERF_CPU_THROTTLE is set, to emulate a slower machine. */
export async function throttle(page: Page) {
  if (THROTTLE <= 1) return
  const cdp = await page.context().newCDPSession(page)
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: THROTTLE })
}

export type Timing = {
  /** Input (pointerdown/keydown) to the next paint after the UI is ready. */
  ready: number
  /** Longest Event Timing duration among events caused by the interaction. */
  inp: number
  /** Total long-task time (main-thread blocking over 50 ms) during the interaction. */
  blocking: number
}

/**
 * Times an interaction the way a person perceives it, measured inside the page so test-harness
 * latency is excluded: from the input event's timestamp to the first frame painted after
 * `done(arg)` becomes true. `done` runs in the page every frame, so it must be self-contained.
 */
export async function interaction<A>(page: Page, act: () => Promise<unknown>, done: (arg: A) => boolean, arg?: A): Promise<Timing> {
  await page.evaluate(
    ({ src, arg }) => {
      type P = { t0: number; end: number }
      const p = (window as unknown as { __perf: P }).__perf
      p.t0 = 0
      p.end = 0
      const check = new Function("arg", `return (${src})(arg)`) as (a: unknown) => boolean
      const mark = (e: Event) => {
        if (!p.t0) p.t0 = e.timeStamp || performance.now()
      }
      for (const type of ["pointerdown", "keydown"]) addEventListener(type, mark, { capture: true, once: true })
      const frame = () => {
        let ok = false
        try {
          ok = !!p.t0 && check(arg)
        } catch {
          /* not ready yet */
        }
        // The frame after the one where the result is in the DOM is the one that shows it.
        if (ok) requestAnimationFrame((t) => (p.end = Math.max(t, performance.now())))
        else requestAnimationFrame(frame)
      }
      requestAnimationFrame(frame)
    },
    { src: done.toString(), arg },
  )
  await act()
  await page.waitForFunction(() => (window as unknown as { __perf: { end: number } }).__perf.end > 0, null, { timeout: 15_000 })
  return page.evaluate(() => {
    const p = (window as unknown as { __perf: { t0: number; end: number; events: { start: number; duration: number }[]; longtasks: { start: number; duration: number }[] } }).__perf
    const inp = Math.max(0, ...p.events.filter((e) => e.start >= p.t0 - 1).map((e) => e.duration))
    const blocking = p.longtasks.filter((e) => e.start >= p.t0 - 1).reduce((s, e) => s + Math.max(0, e.duration - 50), 0)
    return { ready: p.end - p.t0, inp, blocking }
  })
}

/** Records the three numbers of an interaction against standard budgets. */
export function recordInteraction(name: string, t: Timing, readyBudget: number) {
  record(`${name} · ready`, t.ready, readyBudget)
  record(`${name} · input→paint`, t.inp, BUDGET.inp)
  record(`${name} · main-thread blocking`, t.blocking, BUDGET.instant)
}

/** Page load metrics from the navigation and paint timelines. */
export async function loadMetrics(page: Page) {
  await page.waitForLoadState("load")
  await page.waitForTimeout(300)
  return page.evaluate(() => {
    const nav = performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming
    const fcp = performance.getEntriesByName("first-contentful-paint")[0]?.startTime ?? 0
    const p = (window as unknown as { __perf: { lcp: number; cls: number; longtasks: { duration: number }[] } }).__perf
    // Split scripts into what the first screen needs (requested before DOMContentLoaded: the entry
    // module and its preloads) and what the app prefetches in the background once it's idle.
    const js = performance
      .getEntriesByType("resource")
      .filter((r) => (r as PerformanceResourceTiming).initiatorType === "script" || r.name.endsWith(".js")) as PerformanceResourceTiming[]
    const size = (rs: PerformanceResourceTiming[]) => rs.reduce((s, r) => s + (r.encodedBodySize || 0), 0)
    const critical = js.filter((r) => r.startTime <= nav.domContentLoadedEventEnd)
    const prefetched = js.filter((r) => r.startTime > nav.domContentLoadedEventEnd)
    return {
      ttfb: nav.responseStart,
      dcl: nav.domContentLoadedEventEnd,
      fcp,
      lcp: p.lcp || fcp,
      cls: p.cls,
      blocking: p.longtasks.reduce((s, e) => s + Math.max(0, e.duration - 50), 0),
      jsKB: size(critical) / 1024,
      prefetchKB: size(prefetched) / 1024,
    }
  })
}

/** Scrolls a page and returns the longest gap between frames (jank). */
export async function scrollJank(page: Page, distance = 3000) {
  await page.evaluate(() => {
    const w = window as unknown as { __frames: number[]; __stop: boolean }
    w.__frames = []
    w.__stop = false
    const tick = (t: number) => {
      w.__frames.push(t)
      if (!w.__stop) requestAnimationFrame(tick)
    }
    requestAnimationFrame(tick)
  })
  for (let y = 0; y < distance; y += 150) {
    await page.mouse.wheel(0, 150)
    await page.waitForTimeout(16)
  }
  await page.waitForTimeout(200)
  return page.evaluate(() => {
    const w = window as unknown as { __frames: number[]; __stop: boolean }
    w.__stop = true
    const f = w.__frames
    let worst = 0
    for (let i = 1; i < f.length; i++) worst = Math.max(worst, f[i] - f[i - 1])
    return worst
  })
}
