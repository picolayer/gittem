# Website personas and walkthrough

These are the people who land on [gittem.com](https://gittem.com), what each one wants from the first 30 seconds, and how the page served them. In-app personas are in [user-stories.md](user-stories.md). Walkthrough date: 2026-12-16.

## Personas

| | Who | Arrives from | Wants to know in 30 seconds | Leaves if |
|---|---|---|---|---|
| **Maya**, agent orchestrator | Senior engineer running 4–8 Claude Code or Codex agents at once, each in a worktree | A post or a friend's link | Will this stop my agents colliding and tell me when they're done? Does it plug into my agent today? | They can't tell what it does without reading paragraphs |
| **Leo**, solo builder | Indie developer with a MacBook and a Mac mini at home, burning tokens | Hacker News | Can my spare machine do the work, and will my agents use fewer tokens? How fast can I try it? | Setup looks like a weekend project, or it smells like enterprise software |
| **Theo**, tech lead | Owns a team repo and its review queue; half the PRs are now agent-written | A teammate's Slack message | What is it, in one line? Can it show me what's risky across all this agent work? | The pitch is vague or hype-heavy |
| **Jordan**, platform and security | Owns CI, machines and compliance; must approve any new tool | Theo asks "can we run this?" | Where does our code go? Is it open source, and under what license? | Code leaves our machines, or the license is unclear |
| **Ana**, skeptical open-source dev | Reads the source before the marketing | GitHub trending | What actually works today, versus the vision? Real numbers, not adjectives | Claims have no numbers, or the page oversells a proof of concept |

## Walkthrough of the previous page

The previous page had a long headline, a four-line intro, a diagram, a "What it is" paragraph pair, six text-heavy cards and a build block.

| Persona | What happened | Verdict |
|---|---|---|
| Maya | The headline ("For the way code gets written now") says nothing about agents colliding. The answer is in card 2 of 6, below the fold. | Has to dig. Might bounce. |
| Leo | "Your machines as one pool" is card 4 of 6. Token savings sit inside a long sentence. The build step is fine for this persona. | Interested, but has to read everything to find it. |
| Theo | Wants one line. Gets a three-line headline, then four lines of intro, then two paragraphs. | Too much text. Doesn't finish. |
| Jordan | "Runs on your own machines" is mentioned once, mid-paragraph. Open source and MIT appear only in the footer and a small note. | Can't find the answers quickly. |
| Ana | 87–97% appears once in body text; no other numbers. "Proof of concept" is hidden in a footnote. | Suspects marketing. |

Common problems: too much prose, the headline doesn't say what the tool is, and the facts each persona needs are buried.

## What the page does now

| Persona | Where the answer is | Verdict |
|---|---|---|
| Maya | Headline: "One hub for all your coding agents." First "Built for" card: see every agent's work and get warned before two collide. Claude Code and Codex are named in the diagram. | Gets it in one screen. |
| Leo | Numbers row: 87–97% fewer tokens. "Built for" card: the Mac mini keeps agents running when the laptop sleeps. Three commands to try it. | Tries it. |
| Theo | One headline line and one sentence. "Built for" card: one screen for what's risky. | Understands in 10 seconds; forwards it. |
| Jordan | Numbers row: self-hosted, MIT. "Built for" card: your code stays on your machines. | Has the answers. |
| Ana | Measured numbers up front (87–97% fewer tokens, 85% of conflict warnings real, 0.21 s wake-up), "early proof of concept" stated plainly, source one click away. | Trusts it enough to read the code. |

## Rules for the page

- Lead with what gittem is, in one line. No slogans.
- Each persona finds their answer without scrolling past prose: one short line per point.
- Only measured numbers, and say where it's early.
- Describe gittem's own value; don't frame it around other products.
