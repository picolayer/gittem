// Takes the screenshots on gittem.com and in docs/guide, in both themes, from a hub of its own.
//
//   node scripts/site/media/shots.mjs [--gm target/release/gm] [--only conflicts,team] [--session]
//
// It needs a built gm, perf's Playwright (once: cd perf && pnpm install) and cwebp. Everything
// lives in a temporary folder with its own HOME, so nothing of yours can show up: the project is a
// clone of this repository, the worktrees and their edits are made up here, and the teammate is a
// second hub started with GITTEM_DEMO=1. --session prints what a hook tells an agent there, for
// the terminal on the landing page, instead of taking pictures.
import { execFileSync, spawn } from "node:child_process"
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs"
import { createRequire } from "node:module"
import { tmpdir } from "node:os"
import { dirname, join, resolve } from "node:path"
import { setTimeout as sleep } from "node:timers/promises"
import { fileURLToPath } from "node:url"

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../..")
const arg = (name) => (process.argv.includes(name) ? process.argv[process.argv.indexOf(name) + 1] : undefined)
const gm = resolve(arg("--gm") ?? join(root, "target/release/gm"))
const only = arg("--only")?.split(",")
const out = join(root, "docs/images")

const SHOTS = [
  { name: "home", path: "/" },
  { name: "conflicts", path: "/conflicts" },
  { name: "worktrees", path: "/worktrees" },
  { name: "code", path: "/code" },
  { name: "context", path: "/context" },
  { name: "team", path: "/team" },
]

const tmp = realpathSync(mkdtempSync(join(process.platform === "win32" ? tmpdir() : "/tmp", "gittem-demo-")))
const running = []

/** The environment of one made-up person: a HOME of their own, and no tokens from yours. */
function person(name) {
  const home = join(tmp, name)
  mkdirSync(home, { recursive: true })
  const cap = name[0].toUpperCase() + name.slice(1)
  writeFileSync(join(home, ".gitconfig"), `[user]\n\tname = ${cap}\n\temail = ${name}@example.invalid\n[init]\n\tdefaultBranch = main\n`)
  return { PATH: process.env.PATH, HOME: home, GITTEM_HOME: join(home, ".gittem"), GITTEM_DEMO: "1", GITTEM_FETCH: "off", GITTEM_TOKEN: `demo-${name}`, LANG: "en_US.UTF-8" }
}
const run = (env, cmd, args, opts = {}) => execFileSync(cmd, args, { env, encoding: "utf8", stdio: ["pipe", "pipe", "pipe"], ...opts })

async function hub(env, repo, port) {
  const child = spawn(gm, ["hub", "--listen", `127.0.0.1:${port}`, "--team-listen", `127.0.0.1:${port + 1}`, "--repo", repo, "--name", "demo hub"], { env, cwd: repo, stdio: "ignore" })
  running.push(child)
  env.GITTEM_HUB = `http://127.0.0.1:${port}`
  for (let i = 0; i < 100; i++) {
    const ok = await fetch(`${env.GITTEM_HUB}/api/overview`, { headers: { authorization: `Bearer ${env.GITTEM_TOKEN}` } }).then((r) => r.ok, () => false)
    if (ok) return
    await sleep(200)
  }
  throw new Error(`the hub on ${port} didn't start`)
}

function edit(dir, file, from, to) {
  const p = join(dir, file)
  const text = readFileSync(p, "utf8")
  if (!text.includes(from)) throw new Error(`${file} has changed: update the edits in shots.mjs (looked for ${JSON.stringify(from)})`)
  writeFileSync(p, text.replace(from, to))
}
const commit = (env, dir, message) => run(env, "git", ["-C", dir, "commit", "-qam", message])

try {
  const sam = person("sam")
  const maya = person("maya")
  const repo = join(tmp, "gittem")
  run(sam, "git", ["clone", "-q", "--no-hardlinks", root, repo])
  // An address nothing answers at: teammates' clones match by it, and no forge is asked.
  const origin = (env, dir) => run(env, "git", ["-C", dir, "remote", "set-url", "origin", "https://git.example.invalid/demo/gittem.git"])
  origin(sam, repo)
  const tree = (name, folder) => {
    const dir = join(repo, folder, name)
    run(sam, "git", ["-C", repo, "worktree", "add", "-q", "-b", name, dir])
    return dir
  }
  appendFileSync(join(repo, ".git/info/exclude"), ".claude/\n.codex/\n.cursor/\n")

  // Two agents change the same lines, a third removes a function a fourth starts to use.
  const git = "crates/gm/src/hub/worktrees.rs"
  const subject = "/// A commit's subject line.\npub fn subject(repo: &Path, sha: &str) -> Option<String> {\n    git::read(repo, &[\"log\", \"-1\", \"--format=%s\", sha]).map(|s| s.trim().to_string())\n}\n"
  const short = tree("feat/short-subjects", ".claude/worktrees")
  edit(short, git, subject, subject.replace("s.trim().to_string()", "s.trim().chars().take(72).collect()"))
  commit(sam, short, "feat(worktrees): cut long commit subjects")
  const body = tree("fix/empty-subjects", ".codex/worktrees")
  edit(body, git, subject, subject.replace(".map(|s| s.trim().to_string())", ".map(|s| s.trim().to_string()).filter(|s| !s.is_empty())"))
  const drop = tree("refactor/agent-names", ".cursor/worktrees")
  edit(drop, git, "pub fn agent_for(path: &Path)", "pub fn agent_from_path(path: &Path)")
  commit(sam, drop, "refactor(worktrees): say where the agent's name comes from")
  const uses = tree("feat/agent-in-status", ".claude/worktrees")
  edit(uses, git, "/// Full status of one worktree.", "/// The agent's name for the status line.\npub fn agent_label(path: &Path) -> String {\n    agent_for(path).unwrap_or_else(|| \"you\".into())\n}\n\n/// Full status of one worktree.")
  commit(sam, uses, "feat(status): show the agent")

  const session = process.argv.includes("--session")
  const port = session ? 7491 : 7481
  // The agent whose session this is: it's about to edit the lines two others changed.
  const next = session ? tree("feat/subject-in-tooltip", ".claude/worktrees") : null
  await hub(sam, repo, port)

  if (session) {
    await sleep(12000)
    edit(next, git, subject, subject.replace("%s", "%s%n%an"))
    const hook = { session_id: "demo", cwd: next, hook_event_name: "PostToolUse", tool_name: "Edit", tool_input: { file_path: join(next, git), old_string: subject, new_string: subject.replace("%s", "%s%n%an") } }
    console.log(run(sam, gm, ["context", "hook"], { cwd: next, input: JSON.stringify(hook) }))
  } else {
    const theirs = join(tmp, "maya", "gittem")
    run(maya, "git", ["clone", "-q", "--no-hardlinks", root, theirs])
    origin(maya, theirs)
    run(maya, "git", ["-C", theirs, "switch", "-qc", "perf/faster-status"])
    edit(theirs, git, subject, subject.replace("\"log\", \"-1\"", "\"show\", \"-s\""))
    await hub(maya, theirs, port + 2)
    const invite = run(sam, gm, ["team", "invite"]).match(/gittem-invite:[^\s'"]+/)?.[0]
    run(maya, gm, ["team", "join", invite])
    for (const [name, kind] of [["laptop", "laptop"], ["mac-mini", "desktop"]]) {
      running.push(spawn(gm, ["node", "--name", name, "--kind", kind, "--workdir", repo], { env: { ...sam, GITTEM_HOME: join(tmp, name) }, stdio: "ignore" }))
    }
    await sleep(12000)

    const { chromium } = createRequire(join(root, "perf/package.json"))("@playwright/test")
    mkdirSync(out, { recursive: true })
    const browser = await chromium.launch()
    const take = async (theme) => {
      const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 2 })
      await context.addInitScript((t) => localStorage.setItem("gittem.theme", t), theme)
      const page = await context.newPage()
      await page.goto(`${sam.GITTEM_HUB}/?token=${sam.GITTEM_TOKEN}`)
      for (const shot of SHOTS.filter((s) => !only || only.includes(s.name))) {
        await page.goto(sam.GITTEM_HUB + shot.path)
        await page.locator("[data-slot=page-header], h1").first().waitFor()
        await sleep(3000)
        const png = join(tmp, `${theme}.png`)
        await page.screenshot({ path: png, animations: "disabled" })
        run(process.env, "cwebp", ["-quiet", "-q", "82", "-m", "6", png, "-o", join(out, `${shot.name}-${theme}.webp`)])
        console.log(`${shot.name}-${theme}.webp`)
      }
      await context.close()
    }
    await Promise.all(["light", "dark"].map(take))
    await browser.close()
  }
} finally {
  for (const child of running) child.kill()
  await sleep(500)
  rmSync(tmp, { recursive: true, force: true, maxRetries: 5 })
}
