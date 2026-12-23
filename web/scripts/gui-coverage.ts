// The GUI shows everything the hub can show: every route under /api has a caller in web/src, or
// is listed below with why only agents and the CLI use it. Run by `pnpm lint`.
import { readFileSync, readdirSync, statSync } from "node:fs"
import { join } from "node:path"

const here = import.meta.dirname
const hub = join(here, "../../crates/gm/src/hub")

/** Routes agents and the CLI use and a person has no reason to: why, for each. */
const AGENT_ONLY: Record<string, string> = {
  "/context":
    "what the hooks tell an agent before it reads or edits a file; Agent context shows the ledger of it",
  "/team/who":
    "who else works on some paths, for an agent about to edit them; Team and Conflicts show it",
  "/team/pair":
    "one hub calls another's, signed, to pair; Team has Invite and Join",
  "/team/hello":
    "one hub calls another's, signed, to be introduced to the team",
  "/team/feed":
    "one hub calls another's, signed, for its messages and work; Team shows them",
  "/team/nudge":
    "one hub calls another's, signed, to say there is something new",
  "/team/parse/{repo}": "one hub calls another's, signed, for parsed code",
  "/team/cas/{hash}": "one hub calls another's, signed, for a cached file",
  "/team/ac/{key}": "one hub calls another's, signed, for a cache entry",
  "/cache/stats":
    "`gm cache stats`; Team's Cache tab gets the same numbers from /api/team",
  "/cache/cas/{hash}": "build tools read and write the shared cache",
  "/cache/ac/{key}": "build tools read and write the shared cache",
  "/cache/kv/{*key}": "build tools read and write the shared cache",
  "/cache/blob": "`gm cache` stores a build output",
  "/github-app/new/{state}":
    "the page Settings sends the browser to, to make a GitHub App",
  "/github-app/created": "the page GitHub returns the browser to",
  "/checks/run":
    "GET /api/checks, which the Checks tab calls, runs the same; POST also tells agents on the event stream",
  "/nodes/connect":
    "the WebSocket a node opens to join the hub; Nodes shows them",
  "/repo/snapshot": "how a node copies a project's code from the hub",
  "/resources/{name}/need":
    "an agent's hook holding its lease before a command; Resources shows the leases and has Start",
  "/resources/{name}/ran":
    "an agent's hook after a command, so the hub reads what it started; Resources shows the result",
  "/extensions/{id}/call":
    "an agent's call of an extension's tool; Extensions lists the tools and the calls",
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

function files(dir: string, ext: RegExp): string[] {
  return readdirSync(dir).flatMap((f) => {
    const p = join(dir, f)
    return statSync(p).isDirectory() ? files(p, ext) : ext.test(f) ? [p] : []
  })
}

/** A path with its parameters blanked: `/jobs/{id}` and `/jobs/${q(id)}` are both `/jobs/{}`. */
const blank = (path: string) => path.replace(/\{[^}]*\}/g, "{}")

/** The hub paths a piece of TypeScript names, whole, without their queries. */
function pathsIn(code: string): string[] {
  const out: string[] = []
  for (const m of code.matchAll(/["`]\/api(?=\/)/g)) {
    let path = ""
    let i = m.index + m[0].length
    while (i < code.length && !/["`?\s]/.test(code[i])) {
      if (!code.startsWith("${", i)) {
        path += code[i++]
        continue
      }
      // `${refresh ? "?refresh=true" : ""}` right after a word is the query: the path is whole.
      if (!path.endsWith("/")) break
      let depth = 0
      i++
      do {
        if (code[i] === "{") depth++
        else if (code[i] === "}") depth--
        i++
      } while (depth)
      path += "{}"
    }
    out.push(path)
  }
  return out
}

const uncommented = (code: string) =>
  code.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "")
const client = join(here, "../src/api/client.ts")
const web = files(join(here, "../src"), /\.tsx?$/)
  .filter((f) => f !== client)
  .map((f) => uncommented(readFileSync(f, "utf8")))
  .join("\n")

// A client method counts when something calls it; its definition alone shows nobody anything.
const [helpers, methods] = uncommented(readFileSync(client, "utf8")).split(
  "export const api = {"
)
const [body, ...rest] = methods.split(/^\}/m)
const called = new Set(pathsIn([web, helpers, ...rest].join("\n")))
for (const m of body.split(/^ {2}(?=\w+:)/m).slice(1)) {
  const name = m.slice(0, m.indexOf(":"))
  if (new RegExp(`\\bapi\\s*\\.${name}\\b`).test(web))
    for (const p of pathsIn(m)) called.add(p)
}

const routes = files(hub, /\.rs$/).flatMap((f) =>
  [...readFileSync(f, "utf8").matchAll(/\.route\(\s*"([^"]+)"/g)].map(
    (m) => m[1]
  )
)
const missing = routes.filter(
  (r) => !(r in AGENT_ONLY) && !called.has(blank(r))
)
const stale = Object.keys(AGENT_ONLY).filter((r) => !routes.includes(r))

if (missing.length || stale.length) {
  for (const r of missing)
    console.error(
      `gui-coverage: /api${r} isn't called in web/src. Show it in the GUI, or add it to AGENT_ONLY in web/scripts/gui-coverage.ts with why only agents need it.`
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
