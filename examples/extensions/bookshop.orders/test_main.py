import json
import os
import pathlib
import subprocess
import sys
import tempfile
import threading
import unittest

import fake_api
import main


class Bookshop(unittest.TestCase):
    def setUp(self):
        self.server = fake_api.serve(0)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.folder = tempfile.TemporaryDirectory()
        self.config = main.CONFIG
        main.CONFIG = pathlib.Path(self.folder.name, "config.json")
        main.CONFIG.write_text(json.dumps({"api": f"http://127.0.0.1:{self.server.server_port}"}))
        os.environ["BOOKSHOP_TOKEN"] = fake_api.TOKEN

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        main.CONFIG = self.config
        self.folder.cleanup()

    def call(self, tool, **args):
        params = {"name": tool, "arguments": args}
        r = main.answer({"id": 1, "method": "tools/call", "params": params})["result"]
        return r["content"][0]["text"], r.get("isError", False)

    def test_looks_things_up(self):
        text, _ = self.call("dashboard")
        self.assertIn("Open orders: 1", text)
        self.assertIn("A Field Guide to Clouds: 2 left", text)
        self.assertEqual(len(self.call("stock", title="clouds")[0].splitlines()), 2)
        self.assertIn("No book with `whales`", self.call("stock", title="whales")[0])
        self.assertEqual(self.call("orders", status="shipped")[0], "#101  shipped  1 x The Lighthouse Atlas")

    def test_reorders(self):
        text, failed = self.call("reorder", isbn="978-0-00-000002-8", copies=20)
        self.assertEqual((text[-10:], failed), ("order #103", False))
        self.assertIn("#103  open  20 x A Field Guide to Clouds", self.call("orders", limit=1)[0])
        self.assertEqual(self.call("reorder", isbn="978-0-00-000002-8", copies=0)[1], True)
        self.assertIn("no book 1", self.call("reorder", isbn="1", copies=1)[0])

    def test_errors_say_what_to_do(self):
        os.environ["BOOKSHOP_TOKEN"] = "old"
        text, failed = self.call("dashboard")
        self.assertTrue(failed and "BOOKSHOP_TOKEN" in text and "old" not in text, text)
        self.assertEqual(self.call("stock"), ("missing title", True))
        main.CONFIG.write_text('{"api": "http://127.0.0.1:9"}')
        self.assertIn("can't reach the bookshop", self.call("dashboard")[0])

    def test_speaks_mcp_over_stdio(self):
        ask = [
            {"id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
            {"method": "notifications/initialized"},
            {"id": 2, "method": "tools/list"},
            {"id": 3, "method": "prompts/list"},
        ]
        program = pathlib.Path(main.__file__)
        run = subprocess.run(
            [sys.executable, str(program)],
            input="".join(json.dumps(m) + "\n" for m in ask),
            capture_output=True,
            text=True,
            timeout=30,
        )
        first, tools, unknown = (json.loads(line) for line in run.stdout.splitlines())
        self.assertEqual(first["result"]["protocolVersion"], "2025-06-18")
        self.assertEqual(
            [t["name"] for t in tools["result"]["tools"]], ["dashboard", "stock", "orders", "reorder"]
        )
        self.assertEqual(unknown["error"]["code"], -32601)


if __name__ == "__main__":
    unittest.main()
