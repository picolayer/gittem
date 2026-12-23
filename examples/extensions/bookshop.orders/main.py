"""Orders and stock of the bookshop, from its REST API. An extension of gittem: it speaks MCP over
stdio. The API's address is in config.json, and its token in BOOKSHOP_TOKEN.
"""

import json
import os
import pathlib
import sys
import urllib.error
import urllib.parse
import urllib.request

CONFIG = pathlib.Path(__file__).with_name("config.json")
# Shorter than runtime.timeout, so a slow API is an error that says so.
API_TIMEOUT = 10
MOST_ORDERS = 50


class ApiError(Exception):
    """What went wrong, in words the caller can act on."""


def api(method, path, body=None, **query):
    base = json.loads(CONFIG.read_text())["api"].rstrip("/")
    query = {k: v for k, v in query.items() if v is not None}
    url = f"{base}{path}" + (f"?{urllib.parse.urlencode(query)}" if query else "")
    request = urllib.request.Request(url, method=method)
    request.add_header("authorization", f"Bearer {os.environ.get('BOOKSHOP_TOKEN', '')}")
    if body is not None:
        request.data = json.dumps(body).encode()
        request.add_header("content-type", "application/json")
    try:
        with urllib.request.urlopen(request, timeout=API_TIMEOUT) as r:
            return json.load(r)
    except urllib.error.HTTPError as e:
        with e:
            said = e.read()
        if e.code == 401:
            raise ApiError("the bookshop refused the token in BOOKSHOP_TOKEN") from e
        try:
            reason = json.loads(said)["error"]
        except (ValueError, KeyError, TypeError):
            reason = e.reason
        raise ApiError(f"the bookshop answered {e.code}: {reason}") from e
    except (urllib.error.URLError, TimeoutError) as e:
        raise ApiError(f"can't reach the bookshop at {base}: {getattr(e, 'reason', e)}") from e


def dashboard(_):
    d = api("GET", "/dashboard")
    low = "\n".join(f"  {b['isbn']}  {b['title']}: {b['copies']} left" for b in d["low_stock"])
    return (
        f"Open orders: {d['open_orders']}\nSold today: {d['sold_today']}\n"
        f"Low stock:\n{low or '  nothing'}"
    )


def stock(args):
    books = api("GET", "/books", title=args["title"])
    if not books:
        return f"No book with `{args['title']}` in its title."
    return "\n".join(f"{b['isbn']}  {b['title']}: {b['copies']} copies" for b in books)


def orders(args):
    limit = min(int(args.get("limit", 10)), MOST_ORDERS)
    found = api("GET", "/orders", status=args.get("status"), limit=limit)
    lines = [f"#{o['id']}  {o['status']}  {o['copies']} x {o['title']}" for o in found]
    return "\n".join(lines) or "No orders."


def reorder(args):
    if args["copies"] < 1:
        raise ApiError("copies has to be 1 or more")
    o = api("POST", "/orders", {"isbn": args["isbn"], "copies": args["copies"]})
    return f"Ordered {o['copies']} x {o['title']} from the publisher: order #{o['id']}"


def schema(required=(), **properties):
    return {"type": "object", "properties": properties, "required": list(required)}


TOOLS = {
    "dashboard": {
        "run": dashboard,
        "description": "The bookshop now: open orders, books sold today, and titles that run out.",
        "inputSchema": schema(),
    },
    "stock": {
        "run": stock,
        "description": "Copies in stock of the books whose title has some words, with their ISBNs.",
        "inputSchema": schema(
            ["title"], title={"type": "string", "description": "Words of the title"}
        ),
    },
    "orders": {
        "run": orders,
        "description": "The newest orders. Use it to find an order's number or status.",
        "inputSchema": schema(
            status={
                "type": "string",
                "enum": ["open", "shipped"],
                "description": "Only orders with this status",
            },
            limit={"type": "integer", "description": f"How many: 10, at most {MOST_ORDERS}"},
        ),
    },
    "reorder": {
        "run": reorder,
        "description": "Buy more copies of a book from the publisher. It spends money.",
        "inputSchema": schema(
            ["isbn", "copies"],
            isbn={"type": "string", "description": "The book's ISBN, from stock"},
            copies={"type": "integer", "description": "How many to buy"},
        ),
    },
}


def call(name, args):
    if name not in TOOLS:
        return {"content": [{"type": "text", "text": f"no tool {name}"}], "isError": True}
    try:
        missing = [r for r in TOOLS[name]["inputSchema"]["required"] if r not in args]
        if missing:
            raise ApiError(f"missing {', '.join(missing)}")
        return {"content": [{"type": "text", "text": TOOLS[name]["run"](args)}]}
    except ApiError as e:
        return {"content": [{"type": "text", "text": str(e)}], "isError": True}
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
            "serverInfo": {"name": "bookshop.orders", "version": "0.1.0"},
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
