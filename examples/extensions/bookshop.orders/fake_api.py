"""A stand-in for the bookshop's API, on this machine only: `python3 fake_api.py` serves it on port
8750 until you stop it. The tests start one of their own. Its token is `demo`.
"""

import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

TOKEN = "demo"
LOW = 3


def data():
    return {
        "books": [
            {"isbn": "978-0-00-000001-1", "title": "The Lighthouse Atlas", "copies": 12},
            {"isbn": "978-0-00-000002-8", "title": "A Field Guide to Clouds", "copies": 2},
            {"isbn": "978-0-00-000003-5", "title": "Clouds and Harbours", "copies": 7},
        ],
        "orders": [
            {"id": 101, "status": "shipped", "copies": 1, "title": "The Lighthouse Atlas"},
            {"id": 102, "status": "open", "copies": 4, "title": "A Field Guide to Clouds"},
        ],
    }


class Handler(BaseHTTPRequestHandler):
    def reply(self, status, body):
        out = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def allowed(self):
        if self.headers.get("authorization") == f"Bearer {TOKEN}":
            return True
        self.reply(401, {"error": "wrong token"})
        return False

    def do_GET(self):
        if not self.allowed():
            return
        url, shop = urlsplit(self.path), self.server.shop
        query = {k: v[0] for k, v in parse_qs(url.query).items()}
        if url.path == "/dashboard":
            low = [b for b in shop["books"] if b["copies"] <= LOW]
            waiting = sum(o["status"] == "open" for o in shop["orders"])
            self.reply(200, {"open_orders": waiting, "sold_today": 5, "low_stock": low})
        elif url.path == "/books":
            words = query.get("title", "").lower()
            self.reply(200, [b for b in shop["books"] if words in b["title"].lower()])
        elif url.path == "/orders":
            status = query.get("status")
            found = [o for o in reversed(shop["orders"]) if status in (None, o["status"])]
            self.reply(200, found[: int(query.get("limit", 10))])
        else:
            self.reply(404, {"error": f"no {url.path}"})

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))))
        if not self.allowed():
            return
        shop = self.server.shop
        book = next((b for b in shop["books"] if b["isbn"] == body.get("isbn")), None)
        if self.path != "/orders" or not book:
            return self.reply(404, {"error": f"no book {body.get('isbn')}"})
        order = {
            "id": shop["orders"][-1]["id"] + 1,
            "status": "open",
            "copies": body["copies"],
            "title": book["title"],
        }
        shop["orders"].append(order)
        self.reply(201, order)

    def log_message(self, *_):
        pass


def serve(port):
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.shop = data()
    return server


if __name__ == "__main__":
    server = serve(int(sys.argv[1]) if len(sys.argv) > 1 else 8750)
    print(f"the bookshop's API is at http://127.0.0.1:{server.server_port}, token {TOKEN}")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
