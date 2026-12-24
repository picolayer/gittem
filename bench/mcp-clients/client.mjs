// One connection of the official TypeScript SDK. Prints what each question got, as JSON.
import { createRequire } from "node:module"
import { pathToFileURL } from "node:url"

const require = createRequire(process.cwd() + "/")
const load = (name) => import(pathToFileURL(require.resolve(name)).href)
const { Client, StreamableHTTPClientTransport } = await load("@modelcontextprotocol/client")
const { StdioClientTransport } = await load("@modelcontextprotocol/client/stdio")

const job = JSON.parse(process.argv[2])
const transport =
  job.over === "http"
    ? new StreamableHTTPClientTransport(new URL(job.url), {
        requestInit: { headers: { Authorization: `Bearer ${job.key}` } },
      })
    : new StdioClientTransport({ command: job.command[0], args: job.command.slice(1), env: job.env })
const mode = job.version === "2025-11-25" ? "legacy" : { pin: job.version }
const client = new Client({ name: "check", version: "1" }, { versionNegotiation: { mode } })
await client.connect(transport)
const tools = (await client.listTools()).tools.map((t) => t.name)
const answers = {}
for (const [name, args] of job.calls) {
  const r = await client.callTool({ name, arguments: args })
  answers[name] = r.isError ? "error" : r.content[0].text
}
console.log(JSON.stringify({ version: client.getNegotiatedProtocolVersion?.() ?? null, tools, answers }))
await client.close()
