import { test } from "@playwright/test"
import http from "node:http"
import fs from "node:fs"
import path from "node:path"
import type { AddressInfo } from "node:net"
import { ROOT } from "./env"
import { interaction, loadMetrics, OBSERVERS, record, recordInteraction, scrollJank, throttle } from "./lib"

/** Serves site/ over HTTP like a static host would (file:// skips the network path). */
let server: http.Server
let base = ""
test.beforeAll(async () => {
  const dir = path.join(ROOT, "site")
  server = http.createServer((req, res) => {
    const p = path.join(dir, decodeURIComponent(new URL(req.url ?? "/", "http://x").pathname))
    const file = fs.existsSync(p) && fs.statSync(p).isDirectory() ? path.join(p, "index.html") : p
    if (!file.startsWith(dir) || !fs.existsSync(file)) return void res.writeHead(404).end()
    const type = file.endsWith(".html") ? "text/html" : file.endsWith(".svg") ? "image/svg+xml" : "application/octet-stream"
    res.writeHead(200, { "content-type": type }).end(fs.readFileSync(file))
  })
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r))
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`
})
test.afterAll(() => server?.close())

test.beforeEach(async ({ page }) => {
  await page.addInitScript(OBSERVERS)
  await throttle(page)
})

test("site · first load", async ({ page }) => {
  await page.goto(base + "/")
  const m = await loadMetrics(page)
  record("site · load · first contentful paint", m.fcp, 300)
  record("site · load · largest contentful paint", m.lcp, 500)
  record("site · load · layout shift (CLS)", m.cls, 0.01, "score", false)
  record("site · load · JavaScript transferred", m.jsKB, 0, "kB", false)
  const bytes = fs.statSync(path.join(ROOT, "site", "index.html")).size / 1024
  record("site · page weight (HTML incl. inline CSS/SVG)", bytes, 30, "kB", false)
})

test("site · nav links and scrolling", async ({ page }) => {
  await page.goto(base + "/")
  for (const [name, target] of [
    ["How it works", "#how"],
    ["Features", "#features"],
  ]) {
    const t = await interaction(
      page,
      () => page.getByRole("link", { name }).click(),
      (h) => location.hash === h,
      target,
    )
    recordInteraction(`site · nav → ${name}`, t, 50)
  }
  await page.evaluate(() => scrollTo(0, 0))
  await page.mouse.move(700, 400)
  record("site · scroll · worst frame", await scrollJank(page, 2500), 34)
})
