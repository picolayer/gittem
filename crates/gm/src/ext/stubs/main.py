"""{description}. An extension of gittem: it speaks MCP over stdio.

One JSON message per line comes in on stdin, and one answer per request goes out on stdout. Print
anything else to stderr: gittem shows its last lines when the extension fails.
"""

import json
import sys


def greet(args):
    """The example tool. Replace it with your own."""
    return f"Hello, {args['name']}"


# What agents, `gm ext run` and the GUI see. The description says when to use the tool, and the
# schema becomes the command line's flags.
TOOLS = {
    "greet": {
        "run": greet,
        "description": "Say hello to someone.",
        "inputSchema": {
            "type": "object",
            "properties": {"name": {"type": "string", "description": "Who to greet"}},
            "required": ["name"],
        },
    },
}


def call(name, args):
    if name not in TOOLS:
        return {"content": [{"type": "text", "text": f"no tool {name}"}], "isError": True}
    try:
        text = TOOLS[name]["run"](args)
        return {"content": [{"type": "text", "text": text if isinstance(text, str) else json.dumps(text)}]}
    except Exception as e:  # The caller gets the reason, and the extension keeps running.
        return {"content": [{"type": "text", "text": f"{type(e).__name__}: {e}"}], "isError": True}


def answer(message):
    """The answer to one message, or None for a notification."""
    if "id" not in message:
        return None
    method, params = message.get("method"), message.get("params") or {}
    if method == "initialize":
        result = {
            "protocolVersion": params.get("protocolVersion", "2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "{id}", "version": "0.1.0"},
        }
    elif method == "tools/list":
        shown = ("description", "inputSchema")
        result = {"tools": [{"name": n, **{k: t[k] for k in shown}} for n, t in TOOLS.items()]}
    elif method == "tools/call":
        result = call(params.get("name"), params.get("arguments") or {})
    elif method == "ping":
        result = {}
    else:
        error = {"code": -32601, "message": f"method not found: {method}"}
        return {"jsonrpc": "2.0", "id": message["id"], "error": error}
    return {"jsonrpc": "2.0", "id": message["id"], "result": result}


if __name__ == "__main__":
    for line in sys.stdin:
        if line.strip():
            reply = answer(json.loads(line))
            if reply:
                print(json.dumps(reply), flush=True)
