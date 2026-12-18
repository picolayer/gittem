import { spawn, type SpawnOptions } from "node:child_process"
import fs from "node:fs"
import { tmpdir } from "node:os"
import path from "node:path"
import { GM, HUB, PORT, RESULTS, ROOT, STATE, TOKEN } from "./env"

/** Starts a dedicated hub and node for the suite, and waits until the code index is ready. */
export default async function globalSetup() {
  fs.mkdirSync(RESULTS, { recursive: true })
  fs.rmSync(path.join(RESULTS, "metrics.jsonl"), { force: true })
  if (!fs.existsSync(GM)) throw new Error(`gm not found at ${GM}. Run: (cd web && pnpm build) && cargo build --release`)

  const log = fs.openSync(path.join(RESULTS, "hub.log"), "w")
  // Own gittem home, so the suite never picks up projects added to a real hub.
  const home = fs.mkdtempSync(path.join(tmpdir(), "gittem-perf-"))
  const opts: SpawnOptions = {
    stdio: ["ignore", log, log],
    env: { ...process.env, GITTEM_TOKEN: TOKEN, GITTEM_HOME: home, GITTEM_OFFLINE: "1" },
  }
  const hub = spawn(GM, ["hub", "--listen", `127.0.0.1:${PORT}`, "--repo", ROOT, "--token", TOKEN, "--name", "perf hub"], opts)

  const deadline = Date.now() + 30_000
  for (;;) {
    try {
      const res = await fetch(`${HUB}/api/code/summary`, { headers: { authorization: `Bearer ${TOKEN}` } })
      if (res.ok && (await res.json())?.symbols > 0) break
    } catch {
      // Not listening yet.
    }
    if (Date.now() > deadline) throw new Error(`hub did not become ready on ${HUB}; see results/hub.log`)
    await new Promise((r) => setTimeout(r, 200))
  }

  const node = spawn(GM, ["node", "--hub", HUB, "--token", TOKEN, "--name", "perf-node", "--workdir", ROOT], opts)
  for (;;) {
    const res = await fetch(`${HUB}/api/nodes`, { headers: { authorization: `Bearer ${TOKEN}` } })
    const nodes = await res.json()
    if (nodes.some((n: { name: string; online?: boolean; status?: string }) => n.name === "perf-node")) break
    if (Date.now() > deadline) throw new Error("node did not connect")
    await new Promise((r) => setTimeout(r, 200))
  }
  fs.writeFileSync(STATE, JSON.stringify({ pids: [node.pid, hub.pid] }))
}
