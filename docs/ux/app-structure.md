# How the app is organized

The app is organized around the questions people ask, not around what was built. Each group in the sidebar answers one question, and a page belongs to the group whose question it answers. Decided December 21, 2026; it replaces the grouping in [user stories](user-stories.md#information-architecture-december-15).

| Group | Question | Pages today | Previews, shown by Settings → Show previews |
|---|---|---|---|
| Home | What needs me? | Home, Inbox | |
| Work | What's happening right now? | Worktrees, Team, Pull requests, Conflicts, Watches | Intents |
| Agents | What are my agents doing? | Agent context, Left behind | Agents, Memory, Agent evals |
| Code | What is this code? | Code, Services, Dependencies, Design system, Changelog | Contracts & APIs |
| Health | Is the code getting better or worse? | Coverage, Dead code, Comments | Review & Health, Security, Benchmarks, UI tests & perf |
| Ship | What's running and live? | Jobs, CI wait | Environments, Promotion & Flags, Releases & Deploy, Observability, Devices & Logs, Apps & Artifacts, Import CI/CD |
| Machines | What runs the work? | Nodes, Resources | |
| Settings | How is it set up? | Settings, Secrets, Roadmap | Integrations, Event log & Backups |

- **One list.** `web/src/nav.ts` holds every page. The sidebar, ⌘K, the Roadmap page and the browser's titles all read it.
- **A preview sits where its finished page will be,** with a "preview" tag, so finishing one changes nothing about where it is.
- **Left behind is under Agents, not Machines.** It lists what agents did, and most of it isn't on a machine: pull requests, pushed branches, cloud changes.
- **URLs don't change with the groups,** and old ones keep working.

## Rules for every page

- **Everything links.** From an error to its deploy, its intent and the symbol, and back. A name of a thing is a link to it.
- **Everything is reachable from ⌘K,** pages and actions, and any screen can hand what it shows to an agent.
- **The app grows with the [stage](../VISION.md#adoption-path-local-first-github-alongside-then-the-cloud).** A section that needs a team hub or the cloud appears when there is one, or takes one line to say how to get it.
- **A phone covers four jobs:** the inbox, steering agents, guided review of an intent, and deploy or rollback. Other pages must work there, but aren't designed for it.

## Where it goes next

Home becomes an **inbox**: one list, most urgent first, of approvals, reviews asked of you, failed CI, conflicts, agents that overlap and disks that are nearly full. Today's counts move into the groups they count. A phone shows the same list.

The **intent page** becomes the core screen, for the unit of work in [§6.1](../spec/02-work-and-review.md#61-intents-not-prs-b1):
- **Header:** the goal in one line, the risk zone, "explain this change", and where it is in its lifecycle.
- **Evidence:** the hard gates as a checklist, whether the change does what was asked, what the reviewing agents found, and a person's review when one is needed.
- **Tabs:** Changes (by symbol), Variants and previews, Activity, Decisions, Deploys.
- Next to GitHub, an intent wraps one or more pull requests, so people still see something they know.

| # | Step | Status |
|---|---|---|
| U1 | The eight groups, with no change to the pages | built |
| U2 | Home as the inbox, from what the hub already knows | [the Inbox page](../guide/inbox.md) is built; Home still shows the counts |
| U3 | The intent page, laid out on sample data | planned |
| U4 | Links between everything that names something else | in part: worktrees, pull requests, conflicts and watches link to each other |
| U5 | The phone layout for the four jobs | planned |
| U6 | Actions in ⌘K, and "ask an agent" on every screen | planned |
