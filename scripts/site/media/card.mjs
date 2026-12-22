// Draws site/og.png, the 1200 x 630 card shown when a gittem.com link is shared, from the
// landing page's own wordmark, font and colors.
//
//   node scripts/site/media/card.mjs        (once: cd perf && pnpm install)
import { readFileSync } from "node:fs"
import { createRequire } from "node:module"
import { dirname, resolve } from "node:path"
import { fileURLToPath } from "node:url"

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../..")
const { chromium } = createRequire(resolve(root, "perf/package.json"))("@playwright/test")

const landing = readFileSync(resolve(root, "site/index.html"), "utf8")
const wordmark = landing.match(/<svg viewBox="30 -750 2820 930"[\s\S]*?<\/svg>/)[0]
const font = readFileSync(resolve(root, "site/fonts/jersey25.woff2")).toString("base64")
const grain = landing.match(/--grain: (url\("[^"]+"\));/)[1]

const html = `<!doctype html><style>
@font-face { font-family: "Jersey 25"; src: url(data:font/woff2;base64,${font}) format("woff2"); }
* { box-sizing: border-box; margin: 0; }
body { width: 1200px; height: 630px; padding: 48px; background: ${grain}, #ececec; color: #0a0a0a; }
.panel { height: 100%; padding: 56px; display: flex; flex-direction: column; justify-content: space-between;
  background: #f7f7f7; border: 2px solid #0a0a0a; box-shadow: 8px 8px 0 #0a0a0a; }
svg { height: 56px; width: auto; align-self: flex-start; }
h1 { font: 400 125px/0.9 "Jersey 25"; }
p { font: 400 50px/1 "Jersey 25"; color: #606060; }
</style><div class="panel">${wordmark}<div><h1>Agentic Codebase</h1></div><p>One hub for all your coding agents</p></div>`

const browser = await chromium.launch()
const page = await browser.newPage({ viewport: { width: 1200, height: 630 } })
await page.setContent(html)
await page.evaluate(() => document.fonts.ready)
await page.screenshot({ path: resolve(root, "site/og.png") })
await browser.close()
console.log("wrote site/og.png")
