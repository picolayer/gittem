import { expect, type Page } from "@playwright/test"
import { BUDGET, interaction, record, recordInteraction, scrollJank } from "./lib"

const mod = process.platform === "darwin" ? "Meta" : "Control"
const h1 = () => document.querySelector("main h1")?.textContent ?? ""

async function open(page: Page, route: string) {
  await page.goto(new URL(route, page.url()).href)
  await page.locator("main h1").first().waitFor()
}

/** Clicking every sidebar item must render the next page within budget. */
export async function sidebarNavigation(page: Page, label: string) {
  // Previews on, so the preview pages (hidden from the sidebar by default) are timed too.
  await page.addInitScript(() => localStorage.setItem("gittem.showPreviews", "1"))
  await open(page, "/")
  // In-app routes only: footer links (docs, GitHub) open outside the app.
  const links = await page.$$eval('[data-slot="sidebar-menu-button"][href^="/"]:not([target])', (els) =>
    els.map((a) => ({ href: a.getAttribute("href")!, text: a.textContent?.trim() ?? "" })),
  )
  expect(links.length, "sidebar has navigation links").toBeGreaterThan(5)
  // Visit each route twice: the first visit may load a code-split chunk, the second is warm.
  const worst = { cold: { ready: 0, inp: 0, blocking: 0, route: "" }, warm: { ready: 0, inp: 0, blocking: 0, route: "" } }
  for (const pass of ["cold", "warm"] as const) {
    for (const { href, text } of links) {
      if (new URL(page.url()).pathname === href) continue
      const prev = await page.evaluate(h1)
      const t = await interaction(
        page,
        () => page.locator(`[data-slot="sidebar-menu-button"][href="${href}"]`).first().click(),
        ([href, prev]) => {
          const h = document.querySelector("main h1")?.textContent ?? ""
          return location.pathname === href && h !== "" && h !== prev
        },
        [href, prev] as const,
      )
      const w = worst[pass]
      if (t.ready > w.ready) Object.assign(w, { ready: t.ready, route: `${text} (${href})` })
      w.inp = Math.max(w.inp, t.inp)
      w.blocking = Math.max(w.blocking, t.blocking)
    }
  }
  console.log(`${label}: slowest navigation, first visit: ${worst.cold.route} ${worst.cold.ready.toFixed(0)} ms; return visit: ${worst.warm.route} ${worst.warm.ready.toFixed(0)} ms`)
  recordInteraction(`${label} · navigate, first visit (worst of ${links.length})`, worst.cold, BUDGET.fast)
  recordInteraction(`${label} · navigate, return visit (worst of ${links.length})`, worst.warm, BUDGET.fast)
}

/** ⌘K opens instantly, filters as you type, and Enter navigates. */
export async function commandPalette(page: Page, label: string) {
  await open(page, "/")
  const sel = 'input[placeholder="Jump to a page, symbol or node…"]'
  const opened = await interaction(page, () => page.keyboard.press(`${mod}+k`), (s) => !!document.querySelector(s), sel)
  recordInteraction(`${label} · ⌘K opens`, opened, BUDGET.fast)

  const input = page.locator(sel)
  await input.pressSequentially("jo", { delay: 40 })
  // Filtered: "Jobs" is listed and unrelated pages like "Nodes" are gone.
  const filter = await interaction(
    page,
    () => input.press("b"),
    () => {
      const items = [...document.querySelectorAll("[cmdk-item]")].map((e) => e.textContent?.trim() ?? "")
      return items.some((t) => t.startsWith("Jobs")) && !items.some((t) => t.startsWith("Nodes"))
    },
  )
  recordInteraction(`${label} · ⌘K filter keystroke`, filter, BUDGET.fast)

  const go = await interaction(
    page,
    () => page.keyboard.press("Enter"),
    () => location.pathname === "/jobs" && document.querySelector("main h1")?.textContent === "Jobs",
  )
  recordInteraction(`${label} · ⌘K enter navigates`, go, BUDGET.fast)
}

/** Typing in symbol search shows matching results; opening a symbol shows its references. */
export async function symbolSearch(page: Page, label: string) {
  await open(page, "/code")
  const box = page.getByPlaceholder("Search symbols: handler, Order, place_order…")
  await box.pressSequentially("create_jo", { delay: 60 })
  const typed = await interaction(
    page,
    () => box.press("b"),
    () => {
      const body = document.querySelector("[data-results-for]")
      return body?.getAttribute("data-results-for") === "create_job" && !!body.textContent?.includes("create_job")
    },
  )
  recordInteraction(`${label} · symbol search keystroke → results`, typed, BUDGET.fast)

  const opened = await interaction(
    page,
    () => page.locator("[data-results-for] tr").filter({ hasText: "create_job" }).first().click(),
    () => document.body.innerText.includes("Blast radius"),
  )
  recordInteraction(`${label} · open symbol → references`, opened, BUDGET.fast)

  const tabs: [string, (tab: string) => boolean][] = [
    ["Files", (tab) => document.querySelector('[role="tab"][aria-selected="true"]')?.textContent?.includes(tab) === true && document.querySelectorAll("main table tbody tr").length > 3],
    ["Graph", (tab) => document.querySelector('[role="tab"][aria-selected="true"]')?.textContent?.includes(tab) === true && !!document.querySelector("main svg [data-node]")],
    ["Symbols", (tab) => document.querySelector('[role="tab"][aria-selected="true"]')?.textContent?.includes(tab) === true && !!document.querySelector("[data-results-for]")],
  ]
  for (const [tab, done] of tabs) {
    const t = await interaction(page, () => page.getByRole("tab", { name: tab }).click(), done, tab)
    recordInteraction(`${label} · code tab → ${tab}`, t, BUDGET.fast)
  }
}

/** Running a command from the GUI opens the job and streams output from the node. */
export async function runJob(page: Page, label: string) {
  await open(page, "/jobs")
  const cmd = page.getByPlaceholder("cargo test -p orders")
  await cmd.fill("echo snappy-gui")
  const opened = await interaction(page, () => cmd.press("Enter"), () => /^\/jobs\/job-/.test(location.pathname))
  recordInteraction(`${label} · run job → job page`, opened, BUDGET.fast)
  const output = await page.evaluate(
    () =>
      new Promise<number>((resolve) => {
        const t0 = performance.now()
        const tick = () => {
          const found = [...document.querySelectorAll("main *")].some((e) => e.children.length === 0 && e.textContent === "snappy-gui")
          if (found) resolve(performance.now() - t0)
          else requestAnimationFrame(tick)
        }
        tick()
      }),
  )
  record(`${label} · run job → first output on screen`, opened.ready + output, 300)
}

/** While a job prints thousands of lines, its page keeps up and typing stays instant. */
export async function chattyJob(page: Page, label: string) {
  await open(page, "/jobs")
  const cmd = page.getByPlaceholder("cargo test -p orders")
  await cmd.fill("for i in $(seq 100 299); do seq ${i}00 ${i}39; sleep 0.02; done")
  await cmd.press("Enter")
  // The log is full of lines before the measurement starts.
  await page.waitForFunction(() => (document.querySelector(".bg-term")?.textContent ?? "").includes("15000"), null, { timeout: 20_000 })
  const from = await page.evaluate(() => performance.now())
  const typed = await interaction(
    page,
    () => cmd.pressSequentially("cargo test", { delay: 60 }),
    () => (document.querySelector('input[placeholder="cargo test -p orders"]') as HTMLInputElement | null)?.value === "cargo test",
  )
  const streaming = await page.evaluate(() => !(document.querySelector(".bg-term")?.textContent ?? "").includes("29939"))
  expect(streaming, "the job was still printing while typing was measured").toBe(true)
  record(`${label} · type while a job prints 2,000 lines a second · input→paint`, typed.inp, BUDGET.inp)
  await page.waitForFunction(() => (document.querySelector(".bg-term")?.textContent ?? "").includes("29939"), null, { timeout: 20_000 })
  const blocking = await page.evaluate((t) => {
    const p = (window as unknown as { __perf: { longtasks: { start: number; duration: number }[] } }).__perf
    return p.longtasks.filter((e) => e.start >= t).reduce((s, e) => s + Math.max(0, e.duration - 50), 0)
  }, from)
  record(`${label} · a job prints 2,000 lines a second · main-thread blocking`, blocking, BUDGET.fast)
  // Following the end: the last line is in view.
  const gap = await page.evaluate(() => {
    const el = document.querySelector(".bg-term")!
    return el.scrollHeight - el.scrollTop - el.clientHeight
  })
  expect(gap, "the log follows its end").toBeLessThan(40)
}

/** A dialog opened with the keyboard gives the focus back to its button, and each page has one <main>. */
export async function dialogFocus(page: Page) {
  for (const [route, name] of [
    ["/worktrees", "New worktree"],
    ["/nodes", "Add node"],
    ["/", "Switch project"],
  ] as const) {
    await open(page, route)
    await expect(page.locator("main"), `${route} has one <main>`).toHaveCount(1)
    const button = page.getByRole("button", { name }).first()
    await button.focus()
    await page.keyboard.press("Enter")
    if (name === "Switch project") await page.getByRole("menuitem", { name: "Add project" }).press("Enter")
    const dialog = page.getByRole("dialog")
    await dialog.waitFor()
    await expect.poll(() => dialog.evaluate((d) => d.contains(document.activeElement)), `${name}: the focus is in the dialog`).toBe(true)
    await page.keyboard.press("Escape")
    await dialog.waitFor({ state: "hidden" })
    await expect(button, `${name}: the focus is back on the button`).toBeFocused()
  }
}

/** The theme toggle repaints the whole app; it must stay instant. */
export async function themeToggle(page: Page, label: string) {
  await open(page, "/nodes")
  const before = await page.evaluate(() => document.documentElement.className)
  const t = await interaction(page, () => page.locator("[data-theme-toggle]").click(), (b) => document.documentElement.className !== b, before)
  recordInteraction(`${label} · theme toggle`, t, BUDGET.fast)
  await page.locator("[data-theme-toggle]").click()
}

/** Scrolling long pages stays smooth. */
export async function scrolling(page: Page, label: string) {
  for (const route of ["/nodes", "/intents", "/benchmarks", "/contracts"]) {
    await open(page, route)
    await page.mouse.move(900, 500)
    record(`${label} · scroll ${route} · worst frame`, await scrollJank(page), 34)
  }
}

/** Live updates (a heartbeat every 2 s per node) must not block the main thread while idle. */
export async function idleLiveUpdates(page: Page, label: string) {
  await open(page, "/")
  await page.waitForTimeout(500)
  const start = await page.evaluate(() => performance.now())
  await page.waitForTimeout(6000)
  const blocking = await page.evaluate((start) => {
    const p = (window as unknown as { __perf: { longtasks: { start: number; duration: number }[] } }).__perf
    return p.longtasks.filter((e) => e.start >= start).reduce((s, e) => s + e.duration, 0)
  }, start)
  record(`${label} · idle 6 s with live updates · long tasks`, blocking, BUDGET.instant)
}
