// The GUI shows everything the hub can show: every route under /api has a caller in web/src, or
// is listed below with why only agents and the CLI use it. Run by `pnpm lint`.
import { readFileSync, readdirSync, statSync } from "node:fs"
import { join } from "node:path"

const here = import.meta.dirname
const api = readFileSync(join(here, "../../crates/gm/src/hub/api.rs"), "utf8")

/** Routes agents and the CLI use and a person has no reason to: why, for each. */
const AGENT_ONLY: Record<string, string> = {
  "/checks/run":
    "GET /api/checks, which the Checks tab calls, runs the same; POST also tells agents on the event stream",
  "/nodes/connect":
    "the WebSocket a node opens to join the hub; Nodes shows them",
  "/repo/snapshot": "how a node copies a project's code from the hub",
  "/resources/{name}/need":
    "an agent's hook holding its lease before a command; Resources shows the leases and has Start",
  "/resources/{name}/ran":
    "an agent's hook after a command, so the hub reads what it started; Resources shows the result",
  "/repo/sync": "how a node copies a project's code from the hub",
  "/edit": "agents' edit by symbol name; people edit in their editor",
  "/code/ast": "a file's syntax tree, for agents' structural queries",
  "/code/explore":
    "a question in words, answered as text sized for an agent's context; people search on the Code page",
  "/code/map":
    "a text map of the repository sized for an agent's context; the Code page's graph shows the structure",
  "/code/references/{id}":
    "one symbol's references in pages, for agents; the symbol panel gets them from /api/code/symbols/{id}",
  "/code/precise-references":
    "references from a language server, for an agent renaming or removing a symbol",
  "/verify":
    "records a run from `gm verify --record`; the worktree panel shows it under Verified here",
  "/watch/events":
    "a long-poll for an agent waiting on a watch; the GUI gets the same events on its event stream",
}

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((f) => {
    const p = join(dir, f)
    return statSync(p).isDirectory()
      ? files(p)
      : /\.(ts|tsx)$/.test(f)
        ? [p]
        : []
  })
}
const web = files(join(here, "../src"))
  .map((f) => readFileSync(f, "utf8"))
  .join("\n")

const routes = [...api.matchAll(/\.route\(\s*"([^"]+)"/g)].map((m) => m[1])
const missing = routes.filter((r) => {
  if (r in AGENT_ONLY) return false
  // The static part, before the first path parameter: `/effects/{id}/done` → `/effects/`.
  const stem = r.split("{")[0]
  return !web.includes(`/api${stem}`)
})
const stale = Object.keys(AGENT_ONLY).filter((r) => !routes.includes(r))

if (missing.length || stale.length) {
  for (const r of missing)
    console.error(
      `gui-coverage: /api${r} has no caller in web/src. Show it in the GUI, or add it to AGENT_ONLY in web/scripts/gui-coverage.ts with why only agents need it.`
    )
  for (const r of stale)
    console.error(
      `gui-coverage: AGENT_ONLY lists ${r}, which the hub no longer serves.`
    )
  process.exit(1)
}
console.log(
  `gui-coverage: ${routes.length} hub routes, ${Object.keys(AGENT_ONLY).length} agent-only`
)
