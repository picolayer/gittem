"""A minimal stdio MCP client (JSON-RPC, newline-delimited) for driving the tools' MCP servers."""
import json, os, subprocess, threading, time, queue


class MCP:
    def __init__(self, cmd, env=None, cwd=None, init_timeout=120):
        self.p = subprocess.Popen(cmd, env=env, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL, text=True, bufsize=1)
        self.q = queue.Queue()
        self.i = 0
        threading.Thread(target=self._read, daemon=True).start()
        self.server = self.call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                               "clientInfo": {"name": "ctxbench", "version": "1"}}, timeout=init_timeout)
        self.notify("notifications/initialized", {})

    def _read(self):
        for line in self.p.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                self.q.put(json.loads(line))
            except json.JSONDecodeError:
                pass
        self.q.put(None)

    def notify(self, method, params):
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params}) + "\n")
        self.p.stdin.flush()

    def call(self, method, params, timeout=300):
        self.i += 1
        my = self.i
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": my, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        deadline = time.time() + timeout
        while True:
            left = deadline - time.time()
            if left <= 0:
                raise TimeoutError(f"{method} timed out")
            msg = self.q.get(timeout=left)
            if msg is None:
                raise RuntimeError("server exited")
            if msg.get("id") == my and ("result" in msg or "error" in msg):
                if "error" in msg:
                    raise RuntimeError(json.dumps(msg["error"])[:2000])
                return msg["result"]
            # server-initiated requests (roots/list, sampling): answer with an empty result
            if "method" in msg and "id" in msg:
                self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"roots": []} if msg["method"] == "roots/list" else {}}) + "\n")
                self.p.stdin.flush()

    def tools(self):
        return self.call("tools/list", {})["tools"]

    def tool(self, name, args, timeout=300):
        r = self.call("tools/call", {"name": name, "arguments": args}, timeout=timeout)
        txt = "\n".join(c.get("text", "") for c in r.get("content", []) if c.get("type") == "text")
        return txt, r

    def close(self):
        try:
            self.p.stdin.close()
            self.p.terminate()
            self.p.wait(timeout=5)
        except Exception:
            self.p.kill()
