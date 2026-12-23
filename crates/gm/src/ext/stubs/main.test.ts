import assert from "node:assert/strict"
import { test } from "node:test"

import { answer } from "./main.ts"

const ask = async (method: string, params = {}): Promise<any> =>
  ((await answer({ id: 1, method, params })) as any).result
const call = (name: string, args = {}) =>
  ask("tools/call", { name, arguments: args })

test("greet", async () => {
  const { content } = await call("greet", { name: "Ada" })
  assert.equal(content[0].text, "Hello, Ada")
})

test("an error is an answer", async () => {
  assert.equal((await call("greet")).isError, true)
})

test("every tool is described", async () => {
  for (const t of (await ask("tools/list")).tools)
    assert.ok(t.description && t.inputSchema, t.name)
})
