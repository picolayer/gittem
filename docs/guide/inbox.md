# Inbox: what needs you

One list, over all your projects, of what waits for a person, with the most urgent first. You don't have to look at the other pages to know whether something is wrong.

| | |
|---|---|
| GUI | **Inbox**, at the top of the sidebar, with the number of unread items |
| CLI | [`gm inbox`](../reference/cli.md#gm-inbox) |
| MCP | [`inbox`](../reference/mcp.md#inbox): what concerns the agent's own branch |
| API | [`/api/inbox`](../reference/api.md#inbox-apiinbox) |

## What it lists

| | Item | Leaves when |
|---|---|---|
| **Now** | An agent waits for you to [allow a secret](secrets.md) or a call of [an extension's tool](extensions.md) | You allow or refuse it, or the agent stops waiting |
| **Now** | A [local service](local-services.md) you started died, and gittem isn't starting it again | It runs again, or you stop it |
| **Now** | A branch was pushed with a [credential](checks.md#credentials-in-a-change) in its commits | You revoke it and mark this done, or no remote branch has the commit any more |
| **Now** | A machine is almost out of disk space (less than 5% and 10 GB) | There is room again |
| **Soon** | CI failed on your pull request, or on a branch you pushed | A run of the branch passes, or the pull request closes |
| **Soon** | Changes are requested on your pull request, or a review thread waits for your answer | The review changes, or you push |
| **Soon** | Your pull request is ready to merge | It is merged |
| **Soon** | Your work will [conflict](in-flight.md#conflicts) with other work or its base | It doesn't any more |
| **Soon** | A machine is offline, or low on disk space (less than 10% and 25 GB) | It reconnects, or there is room again |
| **Soon** | A [teammate](team.md) wrote to you | You mark it read on the Team page |
| **When you have time** | Bugs in gittem were [reported](feedback.md), one item for all of them | They are marked done |
| **When you have time** | CI failed on your draft, a laptop is offline, a service an agent started died, agents [left something running](in-flight.md#left-behind) | As above |

**Yours** is a pull request opened by the GitHub account the hub reads with. When a [GitHub App](ci.md#give-the-hub-a-github-app) reads for the hub, there is no such account, and yours is a branch checked out on this machine. Pull requests, runs and worktrees nobody touched for 14 days are left out.

The hub makes the list from what it already knows, so the inbox asks GitHub for nothing. Two things follow:
- An item about GitHub is as fresh as the hub's last look at it.
- The list of pull requests doesn't say which review threads are open. The inbox knows about threads once something asked whether the pull request is ready: `gm wait --until ready`, **Ready?** on Pull requests, or a watch for `ready`.

## One thing is one item

- Twenty failed checks of a branch are one item, and so are the next twenty: the item is updated, not added again.
- A piece of work that will conflict with five others is one item.
- An item closes by itself when its cause is gone.

An item becomes unread again, and leaves **Done**, only when there is news about it: a new commit fails, another thread is opened, a different branch conflicts. A conflict that was resolved and then comes back is news too, and so are changes requested a second time and a disk that fills up again.

## What you do with an item

- **Open it** to go to the page that handles it. That marks it read.
- **Done** puts it away until there is news.
- **Snooze** hides it for a time you choose, at most 30 days. It comes back unread, if it still holds.
- **Allow or refuse** a secret in the inbox itself. That item can't be put away, since an agent is waiting.

With the keyboard: `j` and `k` (or the arrows) move, `Enter` opens, `e` marks done and `s` snoozes.

From a shell:

```sh
gm inbox                       # what needs you, then messages from teammates
gm inbox done 3f9a1c04
gm inbox snooze 3f9a1c04 --for 4h
```

## Desktop notifications

Turn them on in **Settings → Desktop notifications**; your browser asks you to confirm. Only what is under **Now** makes one. It says what kind of thing it is and in which project, never the name of a secret, a command or a path, since others may see your screen. A click opens the inbox.

They need a gittem tab, or the desktop app's window, to be open; it can be in the background. With several tabs open, one of them notifies. A browser allows them only on `localhost` or over https.

## What agents see

An agent's [`inbox`](../reference/mcp.md#inbox) call, and `gm inbox` in an agent's shell, show the items about the branch checked out there and nothing else. An agent can't mark items done or snooze them: it fixes the cause, and the item closes.

## Limits

- Reviews others ask of you aren't listed yet: that would make each of the hub's requests to GitHub cost more.
- The hub keeps 500 open items, and 200 closed ones for a week.
- Notifications go to the browser and the desktop app only, not to Slack or a phone.
