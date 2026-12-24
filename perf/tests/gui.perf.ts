import { test } from "@playwright/test"
import { HUB, TOKEN } from "./env"
import * as flow from "./flows"
import { loadMetrics, OBSERVERS, record, throttle } from "./lib"

test.beforeEach(async ({ page }) => {
  await page.addInitScript(OBSERVERS)
  await throttle(page)
})

test("hub GUI · first load", async ({ page }) => {
  await page.goto(`${HUB}/?token=${TOKEN}`)
  await page.locator("main h1").first().waitFor()
  const m = await loadMetrics(page)
  record("gui · load · first contentful paint", m.fcp, 500)
  record("gui · load · largest contentful paint", m.lcp, 800)
  record("gui · load · layout shift (CLS)", m.cls, 0.05, "score", false)
  record("gui · load · main-thread blocking", m.blocking, 100)
  record("gui · load · JavaScript for first screen", m.jsKB, 250, "kB", false)
  record("gui · load · JavaScript prefetched in background", m.prefetchKB, 500, "kB", false)
})

test.describe("hub GUI · interactions", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto(`${HUB}/?token=${TOKEN}`)
    await page.locator("main h1").first().waitFor()
  })
  test("sidebar navigation", ({ page }) => flow.sidebarNavigation(page, "gui"))
  test("command palette", ({ page }) => flow.commandPalette(page, "gui"))
  test("symbol search", ({ page }) => flow.symbolSearch(page, "gui"))
  test("run a job", ({ page }) => flow.runJob(page, "gui"))
  test("a job that prints a lot", ({ page }) => flow.chattyJob(page, "gui"))
  test("dialogs give the focus back", ({ page }) => flow.dialogFocus(page))
  test("theme toggle", ({ page }) => flow.themeToggle(page, "gui"))
  test("scrolling", ({ page }) => flow.scrolling(page, "gui"))
  test("idle with live updates", ({ page }) => flow.idleLiveUpdates(page, "gui"))
})
