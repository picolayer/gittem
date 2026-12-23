# gittem demo

A five-minute walk through gittem for an audience. To install and run it, follow [getting started](../guide/getting-started.md). The short version:

```sh
scripts/demo.sh                 # hub + this machine + a cloud node (Docker), indexes this repo
SIM_DESKTOP=1 scripts/demo.sh   # also a simulated always-on "mac-mini" node, to show placement
scripts/demo.sh ~/src/some-repo # demo on another repository
scripts/demo.sh stop
```

The demo is most convincing on a large repository with several worktrees and open pull requests, so that Conflicts and Watches have something to show. Connect Claude Code with the `claude mcp add` command the script prints.

## What is real and what is a preview

Everything in the sidebar by default is real and runs on your repository. Pages with sample data are hidden unless **Settings → Show previews** is on; the Roadmap page lists them.

| Group | Real (your data) | Preview (sample data, hidden by default) |
|---|---|---|
| **Home** | What needs attention across everything below; Inbox | |
| **Work** | Worktrees, Team, Pull requests (GitHub PRs, issues, projects), Conflicts, Watches | Intents |
| **Agents** | Agent context, Left behind | Agents, Memory, Agent evals |
| **Code** | Code (symbols, files, graph), Services, Dependencies, Design system, Changelog | Contracts & APIs |
| **Health** | Coverage, Dead code, Comments | Review & Health, Security, Benchmarks, UI tests & perf |
| **Ship** | Jobs (your machines and GitHub Actions), CI wait | Environments, Promotion & Flags, Releases & Deploy, Observability, Devices & Logs, Apps & Artifacts, Import CI/CD |
| **Machines** | Nodes, Resources | |
| **Settings** | Settings, Secrets | Integrations, Event log & Backups |
| **Outside the GUI** | The `gm` CLI and the MCP server | |

References in the code index are matched by name for now. Precise references from SCIP or LSP come later, and the GUI says so.

## Talk track (5 minutes)

1. **Home.** gittem is an agent-first code platform that runs on the machines you already own, next to GitHub. Start at **Needs attention**: likely conflicts, failing checks, stale agent rules, vulnerable packages. Every card is a count that links to the view that explains it.
2. **Worktrees.** Every checkout of the repo, which agent made it, whether it is active right now, and its PR. Filter to **Active now**, then to **PR merged** to show what can be cleaned up.
3. **Conflicts.** Open **Likely conflicts**: pairs of in-flight work that change the same lines, found before anyone merges. Explain the method in one sentence (each branch's hunks are moved into the target's current line numbers, then compared) and the result: 100% recall and 85% pair precision on 69 real PR pairs. Show **Hotspots** and the lockfile advice.
4. **Watches.** "Tell my agent when CI fails." Show the three ways to be woken (`gm wait`, MCP `wait_for`, a wake command that resumes a session) and the recent events. A job failure wakes `gm wait` in about 0.2 s.
5. **Code.** Search a symbol, open it, show references and blast radius, then the graph. Agents get the same through MCP instead of grepping.
6. **Agent context.** The Quality score: how many tokens every session loads, stale rules that point at files that no longer exist, and how many rules are actually enforced. Open **Checks** to show a prose rule turned into a check that `gm check` and agents run.
7. **Claude Code.** Ask "who else is changing `uv.lock`, and what calls `create_job`? Then run the affected tests on the best machine." It calls `conflicts`, `symbol_context` and `run_job` with `affected: true`, and placement picks the always-on machine.
8. **Optional: Nodes and the roadmap.** Show the fabric of machines with live load, stop a node to show it going offline, then turn on **Show previews** and open **Roadmap** for where this is going.

## Performance tests

Every interaction has a time budget, measured inside the page from the input event to the frame that shows the result. Going over the budget fails the test. Run them before a demo after GUI changes.

```sh
(cd web && pnpm build) && cargo build --release   # the hub embeds the GUI
cd perf && pnpm install
pnpm test               # API, hub GUI, website, desktop app
pnpm test:throttled     # the same with the CPU 4x slower, budgets scaled to match
```

The suite starts its own hub on port 7431, plus a desktop app instance with its own data directory, so it doesn't touch a running demo. It covers:
- **API:** latency of every endpoint.
- **First load:** paint timing, layout shift and JavaScript size.
- **Interactions:** sidebar navigation to every page, ⌘K open, filter and Enter, symbol search per keystroke, opening a symbol, code tabs, running a job and seeing its output, and the theme toggle.
- **Ongoing behaviour:** scroll smoothness, and idle main-thread time while live updates stream.
- **Desktop app:** startup time, and the native arrow cursor.

A summary table is printed at the end; the HTML report is in `perf/playwright-report/`.
