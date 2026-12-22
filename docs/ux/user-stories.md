# User stories and UX walkthrough

This document covers who uses gittem and what each of them is trying to get done. Each story is walked through in the real GUI against a large production monorepo (117 pieces of work in flight, 257k symbols). The findings are listed next to the story, and the information architecture at the end follows from them.

Walkthrough date: 2026-12-15, before the navigation rework.

## Personas

| | Who | Runs gittem for | Lives in |
|---|---|---|---|
| **Maya**, agent orchestrator | Senior engineer running 4–8 coding agents at once, each in its own worktree | Keeping parallel agents from colliding, and learning when they are done or broken | Worktrees, Conflicts, Watches, Pull requests |
| **The agent** | Claude Code / Codex talking to `gm mcp` | Orienting in a big repo, avoiding other agents' files, waiting for CI without polling | MCP tools, `gm wait`, `gm check` |
| **Theo**, tech lead | Owns a team monorepo and its review queue | What is risky right now, and whether the codebase and agent rules are getting better or worse | Home, Pull requests, Conflicts, Agent context, Code health |
| **Priya**, new joiner | First week on a large monorepo | What exists, how it fits together, and how the team expects work to be done | Services, Code, Design system, Agent context |
| **Sam**, frontend engineer | Builds UI in an app with its own design system | Reusing components instead of inventing new ones, and keeping agents on-system | Design system, Code |
| **Jordan**, platform engineer | Owns CI, machines, dependencies and compliance | Machines and jobs healthy, licenses and vulnerabilities under control, SBOM on request | Nodes, Jobs, Dependencies |

## Stories, walked through

Severity: **H** blocks or misleads, **M** costs real time, **L** polish.

### Maya: parallel agents

**M1. "I have six agents running. Which ones are about to collide?"**
Path: sidebar → Conflicts → Likely conflicts.
- (H) The pair rows name a worktree or PR but don't link to it. Opening the worktree needs a manual search on Worktrees; opening the PR needs a search on GitHub.
- (M) Worktrees doesn't say whether a worktree has conflict risk, so the question can't be answered from the place Maya already is.
- (L) Conflicts sits between Worktrees and Watches with no visual cue that the three belong together.

**M2. "Tell my agent when its PR's CI fails, so it fixes it without me."**
Path: Watches → New watch.
- (H) The form takes a raw "PR number or branch". Nothing on Worktrees, GitHub or Conflicts offers "watch this", even though those pages are where the PR is on screen.
- (M) Wake jobs show up on Jobs and on the Overview as `export GITTEM_EVENT_KIND=job_failed GITTEM_PR= … GITTEM_EVENT_B64=eyJzZXEiOj…`. The useful part, what woke and why, is buried.
- (L) Watches has no count in the sidebar, so "is anything watching?" needs a click.

**M3. "Agent 3 finished. Is its PR merged, and can I delete the worktree?"**
Path: Worktrees → "PR merged" filter.
- Works: the filter and the "#27401 merged" chip are clear.
- (M) The PR chip isn't a link to the PR.

### The agent (MCP)

**A1. "Before I edit `uv.lock`, who else is changing it?"** `conflicts {paths:["uv.lock"]}` answers with 19 other pieces of work. Works.
**A2. "Wait for CI on #123, then continue."** `wait_for` / `gm wait` work, with exit codes. Works.
**A3. "What rules apply to the file I'm editing?"** `agent_rules` works.
- (M) The docs list MCP tools only as one line at the end of `docs/demo/API.md`. An agent author can't tell which tool to call when without reading the source.

### Theo: tech lead

**T1. "Monday morning: what needs my attention?"**
Path: Home (Overview).
- (H) The home page answers "are my machines up?": nodes, CPU charts, recent jobs, and three marketing cards ("How gittem gets adopted"). None of the high-risk conflicts (27), failing PR checks (9), stale rules (22), vulnerable packages (6) or the context-quality score is on it. Each needs its own page visit.
- (M) The marketing cards are the same problem as the hero removed earlier. They belong on the website.

**T2. "Is our agent context getting better or worse?"**
Path: Agent rules → Quality.
- Works once found, but (M) Quality is the third of seven tabs, and the page is called "Agent rules" although it covers rules, MCP servers, checks and context quality. "Agent context" is what it measures.

**T3. "What can we delete?"**
Path: Code → Dead code tab; Comments → Commented-out code.
- (M) The two halves of the same job, cleanup, live in two places: one is a tab under Code (a navigation page), the other is a top-level page. Neither mentions the other.

**T4. "Which PRs are risky to merge this week?"**
Path: GitHub → Pull requests.
- (H) PR rows show checks and reviews but not conflict risk, although the hub already computed it for every open PR.

### Priya: new joiner

**P1. "What are the services, and where does each one live?"** Services works and is the best entry point, but (L) it sits mid-list under "Live" between GitHub and Dependencies.
**P2. "How does this team want agents to work here?"** Agent rules → Unified rules works.
**P3. "I clicked 'Explain impact' and 'Hosted LSP' on Code. Nothing happened except a 'roadmap' toast."**
- (H) Real pages carry fake controls: Code (Hosted LSP, Explain impact, Trace flow, All repos, History), Nodes (Wake on LAN, Disk & workspaces, Fabric controls), Jobs (Replay locally), Agent rules (central registry, sample "Applied/Useful" numbers). A new user can't tell what works.
- (H) 20 of the 33 sidebar items are previews with sample data ("acme/api", "INT-142"). They make up most of the sidebar, below a "Live" group label that doesn't explain itself, and push real pages out of view. On a laptop screen the real Agent rules item is the last one visible before the previews start.

### Sam: frontend engineer

**S1. "Is there already a Button variant for this?"** Design system → Components works.
**S2. "Do agents know our design rules?"** Design system → Agent guide → Write DESIGN.md works.
- (L) The design system's 71 issues aren't linked from Agent context, although they are rules agents break.

### Jordan: platform engineer

**J1. "Is anything vulnerable or license-incompatible?"** Dependencies → Needs attention works.
**J2. "Run the test suite on the always-on machine."** Jobs works.
- (M) The Jobs list mixes wake jobs and manual jobs with no label (see M2).
**J3. "Where do I change hub settings or sign out?"**
- (H) Settings is marked PREVIEW as a whole page, but it holds the real hub info and Sign out. Theme lives at the bottom of the sidebar instead.

## Cross-cutting findings

1. **The real pages don't link to each other.** In the code, only Overview → Code/Jobs/Nodes and Conflicts → Watches exist. Every other route between related things (worktree ↔ PR ↔ conflict ↔ watch ↔ job) is "remember the name and search".
2. **Previews are mixed into real pages and nav.** It's hard to tell what works.
3. **The sidebar is grouped by what was built, not what the user is doing.** "Live" holds 13 unrelated items; "Work/Quality/Ship/Platform" are all previews.
4. **The home page doesn't aggregate.** Every signal gittem computes is one page away from every other.
5. **Docs are one long API contract.** No per-feature guide, no CLI or MCP reference, and the demo README's real-vs-preview table is out of date.

## Information architecture (December 15)

The first grouping, by the job. Since December 21 the sidebar has eight groups, one for each question people ask: see [how the app is organized](app-structure.md). The rules below the list still hold.

```
Search ⌘K
Home                     what needs attention, across everything below

In flight                work happening right now
  Worktrees              badge: active
  Pull requests          (GitHub mirror: PRs, CI/CD, issues, projects)
  Conflicts              badge: likely conflicts
  Watches                badge: active watches
  Jobs                   badge: running

Codebase                 understand what exists
  Code                   symbols, files, graph
  Services
  Dependencies
  Design system

Health                   make it better
  Agent context          (was Agent rules) quality, findings, checks, coverage, files, rules, MCP
  Dead code              (was a Code tab)
  Comments

System
  Nodes
  Settings               real: hub, appearance, previews, sign out

Roadmap · 20             hidden until "Show previews" is on; one link otherwise
```

Rules behind it:
- **Only working things by default.** Preview pages, preview sections and roadmap-only buttons are hidden unless Settings → Show previews is on. The Roadmap page lists every preview with its stage.
- **Everything that names a thing links to it.** A worktree, PR, job or file chip is a link wherever it appears, and conflict risk and "watch" appear next to every worktree and PR.
- **Home aggregates.** Each "needs attention" card counts something and links to the filtered view that shows it.
- **Names say what the page measures.** Agent context, Pull requests, Dead code.
- **Old URLs keep working.** `/forge`, `/rules` and `/code?tab=dead` keep resolving.

## Status after the rework (2026-12-15)

Fixed, and walked through again on the monorepo:

| Finding | What changed |
|---|---|
| M1: conflict pairs don't link to the work | Every work name on Conflicts links to its worktree or PR. Worktree and PR rows carry a conflict badge that opens Conflicts narrowed to that work (`?work=`). |
| M2: nothing offers "watch this" | A bell on every worktree and open PR row: one click to watch, one to stop, with a toast linking to Watches. |
| M2, J2: wake jobs show the raw `export GITTEM_EVENT_…` prefix | Jobs and Home show a "wake · job failed" tag and the user's own command. |
| M3: PR chip isn't a link | It opens the PR on Pull requests. |
| T1: Home answers "are my machines up?" | Home leads with eight "needs attention" cards (conflicts, failing checks, worktrees, watches, context score, vulnerable packages, dead code, TODOs), each linking to its filtered view. The marketing cards are gone. One new endpoint, `/api/attention`, serves the cards and the sidebar counts. |
| T2: Quality buried, "Agent rules" name | The page is "Agent context" (`/context`), and Quality is the first and default tab. |
| T3: dead code and comments apart | Dead code is its own page next to Comments under Health, and each links to the other. |
| T4: PRs don't show conflict risk | They do, from `/api/conflicts?summary=true` (10 KB instead of 494 KB). |
| P3: previews mixed in | The sidebar shows only working pages (14), plus a Roadmap link. Preview pages, roadmap-only buttons and sample sections are hidden unless Settings → Show previews is on. ⌘K lists previews only once you type. |
| J3: Settings marked preview | Settings is real: hub, theme, Show previews, the MCP command for this hub, sign out. |
| Cross-cutting 5: docs | `docs/` now has an index, a guide per sidebar group, an agent workflow, and CLI, MCP, API and checks references. |

Also found and fixed during the second walkthrough:
- Worktrees whose PR had already merged still showed "rebase" and "conflict". Finished work, meaning the PR is merged or closed and there are no new edits, is now left out of conflict prediction. On the monorepo, work in flight went from 116 to 99 and "needs a rebase" from 19 to 11.
- Home briefly asked for the wrong project and stayed on "computing…". Requests for a newer project now replace older ones.
- A cold deep link showed a blank page while the page's code loaded. A spinner now appears after 300 ms.

Still open:
- The Watches form still takes a raw PR number or branch. The bells cover the common case, but the form could suggest open PRs and worktrees.
- Design-system issues aren't linked from Agent context, although they are rules agents break.
- On Home, for a project without GitHub, the "Failing PR checks" card says "GitHub not connected" but doesn't say how to connect it.
