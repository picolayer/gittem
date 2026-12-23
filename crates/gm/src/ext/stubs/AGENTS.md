# {id}

A gittem extension: a program that gives agents and people your team's own tools. It speaks MCP over stdio.

| File | |
|---|---|
| `gittem-extension.yaml` | What it is, how it starts, and what it asks for |
| `{main}` | The tools |
| `{test}` | Their tests: `{run_tests}` |

## Changing it

1. Add a tool to `TOOLS` in `{main}`, and a test. Say in its description when to use it, and describe each argument: the JSON schema is all a caller sees, and it becomes the flags of `gm ext run`.
2. List what it needs in the manifest under `permissions`: hosts in `network`, names from `[secrets]` in `gittem.toml` in `secrets`, `repo: read` or `write`. Only secrets and events are enforced today, and a person reads the rest before trusting it.
3. A tool that changes something others see (an order, a deploy, a message) goes in `agent.approval`:

   ```yaml
   agent:
     approval: { deploy: required }
   ```

4. Run the tests, then `gm ext validate {id}`.
5. Ask a person to run `gm ext trust {id}`. Agents can't: gittem runs nothing of a new or changed version until a person trusted it.
6. Try it: `gm ext run {id}` lists the tools with their flags, `gm ext run {id} greet --name Ada` calls one, and `gm ext log {id}` shows how calls ended.

## Rules

- stdout is for messages. Print to stderr: gittem shows its last lines when the extension fails.
- Answer within `runtime.timeout` seconds, 60 by default. Return an error with `isError`, and don't exit.
- Never put a secret in an answer or in a file here. Read it from the environment variable of its name.
- Keep answers short: an agent reads all of it. Offer a filter instead of returning everything.
- Files that must last go in the folder `GITTEM_EXTENSION_DATA` names. The code runs from a copy that is replaced with every version.
- Keep dependencies out if you can. If not, install them with `runtime.build`, which runs once per version, in the copy.

The whole manifest: https://gittem.com/docs/reference/config/#gittem-extensionyaml
