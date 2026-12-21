# bench/agents: several agents at once, with gittem and without

Does gittem make a team of agents work better together on a real repository? The features bench
([bench/features](../features)) checks each tool on its own. This one runs coding agents side by
side on tasks that really met in a public repository's history, once with gittem and once
without, and measures what happened to the work.

## The situations

Each comes from a repository's merged pull requests (`mine.py`), not invented:

| kind | what really happened | what goes wrong without help | what gittem should do |
|---|---|---|---|
| **collide** | two pull requests, open at the same time, changed lines close together in the same file | the second to merge hits a conflict, or both merge and the result is wrong | tell both agents, while they work, who else is changing those lines (`conflicts`, the after-edit hook) |
| **correlate** | one pull request used a function another, open at the same time, added | the second agent writes its own copy, or uses a name that isn't there yet | show the other agent's new definition and its work in flight, so the second uses it or waits |
| **base-moved** | while a pull request was open, a commit landed on the base near its lines | the agent finishes on a stale base; the merge conflicts or the tests break after it | say the base moved under the agent's lines, before it finishes (`base`, the stop hook) |

Mined so far (`mined/`, 300 recent merged PRs each): flask 6 collide, 5 base-moved; gin 30 collide,
3 correlate, 17 base-moved; hono 35 collide, 2 correlate, 21 base-moved. The pilot
(`scenarios/pilot.json`) is five of them, picked by reading the pairs: gin's two refactors of the
context getters (collide), gin's recovery log change used by its error comparison (correlate), gin's
`Keys` refactor with main moving under it, hono's two trie-router wildcard fixes, and flask's two
sansio scaffold changes.

## How a run goes (`run.py`)

1. **Start.** A local bare `origin` at the scenario's base, a clone of it, and a worktree per agent
   on its own branch. Every agent starts from the same commit.
2. **Work.** The agents run at the same time. Each gets its pull request's title and description as
   the task, told that other developers work on the repository too, and asked to commit when its
   change builds and passes its tests.
3. **Main moves.** For base-moved scenarios, `main` gets the real upstream commit 30 s after an
   agent first changes a file (`--move-at`), while the work is under way.
4. **Merge queue.** When an agent finishes, its branch merges into `main`. The second to finish meets
   the first one's change, as on a real team. A conflict sends the agent back once, resumed in its
   own session, to bring its branch up to date.
5. **Afterwards.** What merged, the conflicts, new definitions both branches added (a sign one
   wrote its own copy), and with `--tests` the repository's test command on the result.

A hub runs on the repository in both arms. With `baseline` the agents can't see it, so it only
records when gittem would have flagged the overlap: both arms are measured the same way.

**Arms.** Same model, prompts, time budget and machine:
- `baseline`: Claude Code with git worktrees, no MCP servers.
- `gittem`: the same, with gittem's plugin (`plugins/gittem`: hooks and MCP tools) on the hub.

**Replay mode** (`--agent replay`) runs no model: each agent applies its pull request's own
upstream change after a delay, holds it uncommitted for `--hold` seconds, then commits. It checks
the harness and gittem's detection on real collisions, at no cost.

## Metrics

| metric | from |
|---|---|
| merged, and merged only after a retry | the merge queue |
| conflicts at merge | the merge queue |
| duplicate definitions | names both branches define that the base didn't |
| tests pass on the result | `--tests`: the repository's own test command on `main` after the queue |
| when the hub flagged it | the hub, polled every 5 s: high and low overlaps, removals others use, "rebase now" |
| time, turns, tokens, cost per agent | Claude Code's `stream-json` result |
| gittem tool calls | the transcript |

Each scenario runs 3 times per arm; results are per scenario, then summed.

## Results

Haiku 5.5, the five pilot scenarios, three runs of each per arm, `--tests` (published on
[gittem.com/benchmarks](https://gittem.com/benchmarks/#agents)):

| run | arm | merged first try | conflicts at merge | both wrote a new name | tests hold | tokens per agent | stops held: main moved |
|---|---|---|---|---|---|---|---|
| first | baseline | 19 of 27 | 8 | 1 | 14 of 15 | 680,000 | – |
| first | gittem | 18 of 27 | 9 | 0 | 13 of 15 | 1,680,000 | 0 |
| second (gm at `cccf386`) | baseline | 18 of 27 | 9 | 0 | 15 of 15 | 819,000 | – |
| second (gm at `cccf386`) | gittem | 27 of 27 | 0 | 0 | 15 of 15 | 865,000 | 9 |

The first run found two things. Haiku edits mostly through the shell, so gittem's edit hooks never
heard those edits. And the gittem arm loaded the account's claude.ai connectors, which made its
tokens 2.5 times the baseline's. With shell edits heard and the stop held when `main` moved under
the change, each of the 9 collisions was resolved by the agent that made the second change,
before it stopped; without gittem, each failed in the merge queue and took another session. No
run had both agents keep a definition of the same new name.

## First results (replay)

`gin-collide-3963-4080`, replay with the second change 30 s after the first, each held 90 s:
- the hub flagged a high-risk overlap on the same lines of `context.go` 10 s after the second
  change landed in its worktree, 50 s before the first branch merged;
- the second branch then conflicted in the merge queue, as it did upstream.

## Running agents

`--agent claude` runs Claude Code with `--permission-mode bypassPermissions`: it runs whatever
commands it decides to. Run it in a machine of its own with nothing else to reach, such as a Lima
VM with the host blocked (`bench/context/harness/vm-secure.sh` shows how), never on a workstation.
It needs the `claude` CLI signed in there, `gm` on the `PATH`, and each repository's toolchain
(Go for gin, Node for hono, Python for flask).

```sh
python3 bench/agents/mine.py --repo gin-gonic/gin --out bench/agents/mined/gin.json
python3 bench/agents/pick.py --mined bench/agents/mined/gin.json --src $GM_AGENTS_DIR/src/gin-gonic__gin \
    --collide 3963,4080 --out bench/agents/scenarios/pilot.json
python3 bench/agents/run.py --scenario bench/agents/scenarios/pilot.json --id gin-collide-3963-4080 \
    --arm gittem --agent replay                      # free: no model
python3 bench/agents/run.py ... --arm baseline --agent claude --tests
python3 bench/agents/run.py ... --arm gittem --agent claude --tests
# every scenario in both arms, 3 times each, 3 at a time; then the tables
python3 bench/agents/batch.py --scenario bench/agents/scenarios/pilot.json --agent claude \
    --model claude-haiku-5-5 --seeds 3 --parallel 3 --tests
python3 bench/agents/report.py --work $GM_AGENTS_DIR
```

**The machine.** A Lima VM of its own (Ubuntu, 6 CPUs, 12 GiB), with no port forwards, nothing
from the host mounted but a read-only folder holding gittem's source, and the host blocked from
inside (`bench/context/harness/vm-secure.sh`, after every start). `provision.sh` installs the
toolchains; gm is built in the VM from that source. Claude Code signs in there with its own
`claude auth login`, so the agents never hold the host's credentials. Both arms run with
`ENABLE_CLAUDEAI_MCP_SERVERS=false`: the account's claude.ai connectors (mail, chat, drives) aren't
under test, they'd cost every turn tokens, and an agent that runs without asking has no business
with them. The first batch ran without it, and its gittem arm had them loaded: that made its token
counts 2.5× the baseline's, mostly from the connectors' tool lists, not gittem's.

## Limits

- A scenario's base is the older of the two pull requests' parents, so the later one's task can
  mention code that landed in between. Its upstream change mostly still applies: replay applies the hunks that fit and drops the rest.
- The task is the pull request's description; some say little. The repository's own tests on the
  result say whether the work holds together, not whether it matches what upstream merged.
- Two agents per scenario so far. Larger teams (4–8 agents on one repository) are next, from the
  hotspots `mine.py` finds: files that three or more open pull requests changed.
