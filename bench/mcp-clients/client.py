"""One connection of the official Python SDK. Prints what each question got, as JSON."""

import asyncio
import json
import sys

import httpx2
from mcp import Client, StdioServerParameters
from mcp.client.stdio import stdio_client
from mcp.client.streamable_http import streamable_http_client


async def main(job):
    if job["over"] == "http":
        http = httpx2.AsyncClient(headers={"Authorization": f"Bearer {job['key']}"}, timeout=60)
        transport = streamable_http_client(job["url"], http_client=http)
    else:
        transport = stdio_client(StdioServerParameters(command=job["command"][0], args=job["command"][1:], env=job["env"]))
    mode = "legacy" if job["version"] == "2025-11-25" else job["version"]
    async with Client(transport, mode=mode) as c:
        tools = [t.name for t in (await c.list_tools()).tools]
        answers = {}
        for name, args in job["calls"]:
            r = await c.call_tool(name, args)
            answers[name] = "error" if r.is_error else r.content[0].text
        print(json.dumps({"version": str(c.protocol_version), "tools": tools, "answers": answers}))


asyncio.run(main(json.loads(sys.argv[1])))
