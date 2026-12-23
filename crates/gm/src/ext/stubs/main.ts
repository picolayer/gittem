// {description}. An extension of gittem: it speaks MCP over stdio.
//
// One JSON message per line comes in on stdin, and one answer per request goes out on stdout.
// Print anything else with console.error: gittem shows its last lines when the extension fails.
// Node runs this file as it is (22.18 or newer), so there is nothing to build or install.
import { createInterface } from "node:readline"

type Args = Record<string, unknown>
type Tool = {
  description: string
  inputSchema: object
  run: (args: Args) => unknown
}
type Message = {
  id?: number | string
  method?: string
  params?: { name?: string; arguments?: Args; protocolVersion?: string }
}

// What agents, `gm ext run` and the GUI see. The description says when to use the tool, and the
// schema becomes the command line's flags.
const TOOLS: Record<string, Tool> = {
  // The example tool. Replace it with your own.
  greet: {
    description: "Say hello to someone.",
    inputSchema: {
      type: "object",
      properties: { name: { type: "string", description: "Who to greet" } },
      required: ["name"],
    },
    run: ({ name }) => {
      if (typeof name !== "string") throw new Error("name is required")
      return `Hello, ${name}`
    },
  },
}

const text = (s: string, isError = false) => ({
  content: [{ type: "text", text: s }],
  ...(isError ? { isError } : {}),
})

async function call(name = "", args: Args = {}) {
  if (!Object.hasOwn(TOOLS, name)) return text(`no tool ${name}`, true)
  try {
    const out = await TOOLS[name].run(args)
    return text(typeof out === "string" ? out : JSON.stringify(out))
  } catch (e) {
    // The caller gets the reason, and the extension keeps running.
    return text(String(e), true)
  }
}

/** The answer to one message, or null for a notification. */
export async function answer({ id, method, params }: Message) {
  if (id === undefined) return null
  const reply = (result: unknown) => ({ jsonrpc: "2.0", id, result })
  switch (method) {
    case "initialize":
      return reply({
        protocolVersion: params?.protocolVersion ?? "2025-06-18",
        capabilities: { tools: {} },
        serverInfo: { name: "{id}", version: "0.1.0" },
      })
    case "tools/list":
      return reply({
        tools: Object.entries(TOOLS).map(
          ([name, { description, inputSchema }]) => ({
            name,
            description,
            inputSchema,
          })
        ),
      })
    case "tools/call":
      return reply(await call(params?.name, params?.arguments))
    case "ping":
      return reply({})
    default:
      return {
        jsonrpc: "2.0",
        id,
        error: { code: -32601, message: `method not found: ${method}` },
      }
  }
}

if (import.meta.main ?? process.argv[1] === import.meta.filename) {
  for await (const line of createInterface({ input: process.stdin })) {
    if (!line.trim()) continue
    const reply = await answer(JSON.parse(line))
    if (reply) console.log(JSON.stringify(reply))
  }
}
