import { _electron as electron, expect, test, type ElectronApplication, type Page } from "@playwright/test"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { PORT, ROOT, TOKEN } from "./env"
import * as flow from "./flows"
import { OBSERVERS, record } from "./lib"

/**
 * The desktop app, launched as a separate instance (own data dir) pointed at the suite's hub.
 * Same interaction flows as the browser, plus startup time and native-feel checks.
 */
let app: ElectronApplication
let page: Page
let startup = 0

test.beforeAll(async () => {
  const desktop = path.join(ROOT, "desktop")
  const electronPath = require(path.join(desktop, "node_modules", "electron")) as unknown as string
  const userData = fs.mkdtempSync(path.join(os.tmpdir(), "gittem-perf-"))
  const t0 = Date.now()
  app = await electron.launch({
    executablePath: electronPath,
    args: [desktop],
    env: { ...process.env, GITTEM_PORT: String(PORT), GITTEM_TOKEN: TOKEN, GITTEM_USER_DATA: userData },
  })
  page = await app.firstWindow()
  await page.addInitScript(OBSERVERS)
  await page.locator("main h1").first().waitFor({ timeout: 15_000 })
  startup = Date.now() - t0
  // Init scripts apply to the next document; reload so the observers are installed.
  await page.reload()
  await page.locator("main h1").first().waitFor()
})
test.afterAll(async () => app?.close())

test("desktop · startup to first screen", () => {
  record("desktop · launch → first screen", startup, 2500, "ms", false)
})

test("desktop · native feel", async () => {
  const info = await page.evaluate(() => {
    const link = document.querySelector('[data-slot="sidebar-menu-button"]')
    const button = document.querySelector('[data-slot="button"]')
    return {
      desktopClass: document.documentElement.classList.contains("desktop"),
      linkCursor: link ? getComputedStyle(link).cursor : "",
      buttonCursor: button ? getComputedStyle(button).cursor : "",
    }
  })
  expect(info.desktopClass, "GUI knows it runs in the desktop app").toBe(true)
  expect(info.linkCursor, "sidebar items use the arrow cursor, like native apps").toBe("default")
  expect(info.buttonCursor, "buttons use the arrow cursor").toBe("default")
})

test("desktop · sidebar navigation", () => flow.sidebarNavigation(page, "desktop"))
test("desktop · command palette", () => flow.commandPalette(page, "desktop"))
test("desktop · symbol search", () => flow.symbolSearch(page, "desktop"))
test("desktop · run a job", () => flow.runJob(page, "desktop"))
test("desktop · theme toggle", () => flow.themeToggle(page, "desktop"))
test("desktop · scrolling", () => flow.scrolling(page, "desktop"))
