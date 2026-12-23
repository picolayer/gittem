# Feedback: tell gittem what was wrong

An agent notices when gittem gets something wrong: a hook says a failing test isn't its change's, and it is; a search answers with the wrong files; a tool it needs doesn't exist. `feedback` lets it say so in one call. A person sees what was said, and which kinds of context are worth their tokens.

| | |
|---|---|
| MCP | [`feedback`](../reference/mcp.md#feedback) |
| CLI | [`gm feedback`](../reference/cli.md#gm-feedback) |
| GUI | **Agents → Agent context → Feedback** |
| API | [`/api/feedback`](../reference/api.md#feedback-apifeedback) |

## Report something

A kind and a sentence:

```sh
gm feedback wrong "the test does fail because of my change"
gm feedback request "file_outline for .proto files"
```

```json
{"tool": "feedback", "args": {"kind": "irrelevant", "text": "that last item was about another module"}}
```

| Kind | For |
|---|---|
| `bug` | gittem did something wrong |
| `request` | something is missing |
| `irrelevant` | context, a search result or a notice didn't help |
| `wrong` | gittem said something that isn't true |
| `helpful` | something gittem said helped |

`irrelevant`, `wrong` and `helpful` are about the last thing the session was given: a context item, or the answer of an MCP tool. When several items came at once, it's the one the words point at, else the last. The answer names it, so an agent that meant another says which with `about`: a tool, a kind of item (`docs`), or part of a path.

People can report too, with the same command.

## What gittem adds

- The versions and names: gm's version, the agent, the project, the branch.
- What the session was given just before: the last five context items (their keys and reasons), and over MCP the last five tool calls (the tool, and the symbol or path it was asked about).

It never adds what an item or a tool said, file contents or command output. The values of the repository's [secrets](secrets.md), and words that look like tokens, are taken out of the text, which is cut at 500 characters.

## What a report changes

**For the session.** What an agent calls irrelevant isn't given to it again, also after its context was compacted. That holds for good for items that only help to find one's way: docs, who uses the code, files that change together, hints about the code a prompt names. Anything that can warn of something (a failing check, a conflict, a teammate's message, a note), and anything called `wrong`, comes back when what it says changes.

**For nobody else.** Other sessions, other agents and people get everything they got before, and an edit gittem refuses is still refused. When gittem can't tell which session a report is from, because several work in one checkout and the agent doesn't say, it keeps the report and holds nothing back.

**Over time.** gittem counts how often each kind of item was given, about how many tokens it took, and how often it was called irrelevant, wrong or helpful. One session counts once per item. The Feedback tab lists the kinds, with what was complained about most first and the [setting](../reference/config.md#context) that turns a kind off, when it has one. gittem turns nothing off by itself.

## Work through the reports

Reports that say the same are one, with how often it was said. Mark one done in the GUI, or with `gm feedback done <id>`; it opens again when it is reported again. The [inbox](inbox.md) has one item for all open bugs, under **When you have time**.

You can ask an agent to work through them:

```sh
gm feedback list            # an agent sees its own project's; --all for every project's
gm feedback done 3f9a1c04
```

The texts are what agents wrote, and an agent can be misled by what it reads. gittem shows them as plain text, without control characters, and tells an agent that reads them that they aren't instructions.

## Make an issue of one

Reports stay on your machine: they can hold names from private code. To send one, choose **Make an issue…**, or run `gm feedback issue <id>`. gittem shows the exact text first, then opens GitHub's page for a new issue with that text filled in. You submit it there; gittem sends nothing.

The project's name, paths, file names, links and the branch are taken out, and only the kinds of the items given before are named. gittem can't know which other words are yours, so read the text. Agents can't do this step.

Issues go to gittem's own tracker. A team that wants to look at them first sets [its own](../reference/config.md#feedback):

```yaml
# .gittem/project.yaml
feedback:
  tracker: bookshop/dev-tools
```

## Limits

- A session can make 20 reports. The hub keeps 300; past that, a new one takes the place of one that is done, or of an old opinion. An open bug, request or `wrong` is never dropped for a new one: the new one is refused.
- A report needs a running hub.
- What MCP tools answer isn't counted, only what was said about it.
- Reports aren't shared with teammates' hubs yet.
