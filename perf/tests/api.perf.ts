import { test } from "@playwright/test"
import { HUB, TOKEN } from "./env"
import { record } from "./lib"

/** The GUI and agents feel slow if the hub is. These run straight against the local hub. */
const endpoints: [string, string, number][] = [
  ["hub", "/api/hub", 5],
  ["nodes", "/api/nodes", 5],
  ["jobs", "/api/jobs", 5],
  ["code summary", "/api/code/summary", 5],
  ["code files", "/api/code/files", 20],
  ["symbol search (prefix)", "/api/code/symbols?q=cre&limit=50", 15],
  ["symbol search (fuzzy)", "/api/code/symbols?q=crtjb&limit=50", 25],
  // Symbol ids are stable hashes, not positions: resolved from a search at run time.
  ["symbol detail", "symbol:record", 15],
  ["file outline", "/api/code/file?path=crates/gm/src/hub/state.rs", 10],
  ["code graph", "/api/code/graph", 40],
  ["code graph (folder level)", "/api/code/graph?dir=&tests=false", 60],
  // Lockfile inventory (cached after the first scan; registry lookups are off in perf runs).
  ["dependencies", "/api/deps", 60],
  // Design system detection runs per request (tokens, components, variants, import counts).
  ["design system", "/api/design", 60],
  ["services map", "/api/services", 60],
  ["github (cached)", "/api/forge", 60],
  ["agent rules (cached)", "/api/rules", 60],
  ["comments (cached)", "/api/comments", 30],
  ["dead code (cached)", "/api/deadcode", 40],
  ["conflicts (cached)", "/api/conflicts", 30],
  ["context quality", "/api/context-quality", 80],
  ["watches", "/api/watches", 15],
  // Names only: policy (git show of the reviewed copy) and per-stage metadata files.
  ["secrets", "/api/secrets", 30],
  ["local services", "/api/local-services", 30],
  // Template, trash and who made each worktree. Needs a git checkout: skipped when the perf root isn't one.
  ["worktree lifecycle", "git:/api/worktrees/lifecycle", 10],
  // Home and sidebar badges: reads other features' caches, so it's cheap once they're warm.
  ["attention (home, sidebar)", "/api/attention", 20],
  ["repo map (agents)", "/api/code/map?budget=8000", 20],
  ["structural search (agents)", "/api/code/ast?pattern=%24X.unwrap()&lang=rust&limit=50", 100],
  ["team overview (people)", "/api/team", 15],
  ["team board", "/api/team/board", 10],
  ["team messages", "/api/team/messages?reader=me", 10],
  ["teammates on paths (agents)", "/api/team/who?paths=services/readings", 10],
  ["conflict risk per work (badges)", "/api/conflicts?summary=true", 10],
]

async function time(url: string) {
  const t = performance.now()
  const res = await fetch(HUB + url, { headers: { authorization: `Bearer ${TOKEN}` } })
  await res.arrayBuffer()
  if (!res.ok) throw new Error(`${url}: ${res.status}`)
  return performance.now() - t
}

async function resolve(url: string): Promise<string | null> {
  if (url.startsWith("git:")) {
    const res = await fetch(HUB + url.slice(4), { headers: { authorization: `Bearer ${TOKEN}` } })
    await res.arrayBuffer()
    return res.ok ? url.slice(4) : null
  }
  if (!url.startsWith("symbol:")) return url
  const res = await fetch(`${HUB}/api/code/symbols?q=${url.slice(7)}&limit=1`, { headers: { authorization: `Bearer ${TOKEN}` } })
  const [sym] = (await res.json()) as { id: string }[]
  return `/api/code/symbols/${encodeURIComponent(sym.id)}`
}

for (const [name, spec, p95] of endpoints) {
  test(`API ${name}`, async () => {
    const url = await resolve(spec)
    test.skip(url === null, "needs a git checkout")
    if (url === null) return
    for (let i = 0; i < 5; i++) await time(url) // warm up
    const samples: number[] = []
    for (let i = 0; i < 60; i++) samples.push(await time(url))
    samples.sort((a, b) => a - b)
    record(`api · ${name} · p50`, samples[Math.floor(samples.length * 0.5)], p95 / 2, "ms", false)
    record(`api · ${name} · p95`, samples[Math.floor(samples.length * 0.95)], p95, "ms", false)
  })
}

test("API job round trip: submit → first output line", async () => {
  const t = performance.now()
  const res = await fetch(`${HUB}/api/jobs`, {
    method: "POST",
    headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" },
    body: JSON.stringify({ command: "echo perf-roundtrip" }),
  })
  const created = await res.json()
  const id = created.id ?? created.job?.id
  for (;;) {
    const j = await (await fetch(`${HUB}/api/jobs/${id}`, { headers: { authorization: `Bearer ${TOKEN}` } })).json()
    const lines: { text?: string; line?: string }[] = j.logs ?? j.log ?? []
    if (lines.some((l) => (l.text ?? l.line ?? "").includes("perf-roundtrip"))) break
    if (performance.now() - t > 5000) throw new Error("job output never arrived")
    await new Promise((r) => setTimeout(r, 5))
  }
  record("api · job submit → first output", performance.now() - t, 300, "ms", false)
})
