#!/usr/bin/env python3
"""Do the official MCP SDKs' clients work with gittem, and do HTTP and stdio answer the same?

    python3 bench/mcp-clients/run.py --gm target/debug/gm
"""

import argparse
import json
import os
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
PYTHON_SDK = "mcp==2.3.0"
NODE_SDK = "@modelcontextprotocol/client@2.5.0"
VERSIONS = ["2025-11-25", "2026-07-28"]
CALLS = [
    ["read_symbol", {"name": "total"}],
    ["find_references", {"name": "total"}],
    ["gittem", {"tool": "file_outline", "args": {"path": "shop/pay.py"}}],
]


def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def repository(at):
    (at / "shop").mkdir(parents=True)
    (at / "shop/cart.py").write_text("def total(items):\n    return sum(items)\n")
    (at / "shop/pay.py").write_text("from shop.cart import total\n\n\ndef pay(items):\n    return total(items)\n")
    git = ["git", "-c", "user.name=check", "-c", "user.email=check@example.com"]
    for a in (["init", "-q", "-b", "main"], ["add", "."], ["commit", "-q", "-m", "shop"]):
        subprocess.run([*git, *a], cwd=at, check=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--gm", required=True, type=Path)
    gm = str(ap.parse_args().gm.resolve())
    with tempfile.TemporaryDirectory(prefix="gm-mcp-clients-") as t:
        t = Path(t).resolve()
        repository(t / "shop-repo")
        api, mcp = port(), port()
        hub = f"http://127.0.0.1:{api}"
        env = os.environ | {"GITTEM_HOME": str(t / "home"), "GITTEM_HUB": hub, "GITTEM_TOKEN": "check"}
        node = t / "node"
        node.mkdir()
        install = subprocess.Popen(
            ["npm", "install", "--prefix", str(node), "--ignore-scripts", "--no-audit", "--no-fund", "--silent", NODE_SDK]
        )
        log = open(t / "hub.log", "w")
        server = subprocess.Popen(
            [gm, "hub", "--listen", f"127.0.0.1:{api}", "--mcp-listen", f"127.0.0.1:{mcp}", "--repo", str(t / "shop-repo")],
            env=env, stdout=log, stderr=log,
        )  # fmt: skip
        try:
            for _ in range(100):
                r = subprocess.run([gm, "tool", "search_symbols", "query=total"], cwd=t / "shop-repo", env=env, capture_output=True, text=True)
                if "cart.py" in r.stdout:
                    break
                time.sleep(0.2)
            else:
                sys.exit("the hub didn't start:\n" + (t / "hub.log").read_text())
            project = json.loads(subprocess.check_output([gm, "tool", "list_projects"], env=env))["projects"][0]["id"]
            # This hub and its token are the check's own, made above.
            ask = urllib.request.Request(
                f"{hub}/api/mcp-keys",
                json.dumps({"name": "check", "projects": [project]}).encode(),
                {"Authorization": "Bearer check", "Content-Type": "application/json"},
            )
            key = json.load(urllib.request.urlopen(ask))["key"]
            if install.wait() != 0:
                sys.exit("npm couldn't install the TypeScript SDK")
            job = {
                "url": f"http://127.0.0.1:{mcp}/mcp?project={project}&branch=main",
                "key": key,
                "command": [gm, "mcp", "--repo", str(t / "shop-repo")],
                "env": dict(env),
                "calls": CALLS,
            }
            clients = {
                "python": ["uv", "run", "--no-project", "--quiet", "--with", PYTHON_SDK, "python", str(HERE / "client.py")],
                "typescript": ["node", str(HERE / "client.mjs")],
            }
            bad, first = 0, None
            for name, command in clients.items():
                for version in VERSIONS:
                    for over in ("stdio", "http"):
                        r = subprocess.run([*command, json.dumps(job | {"over": over, "version": version})], cwd=node, env=env, capture_output=True, text=True, timeout=90)
                        try:
                            got = json.loads(r.stdout.strip().splitlines()[-1])
                        except (IndexError, ValueError):
                            got, why = None, f"failed: {(r.stderr or r.stdout).strip()[-600:]}"
                        if got:
                            first = first or got["answers"]
                            why = (
                                f"agreed on {got['version']}" if got["version"] != version
                                else "a tool failed" if "error" in got["answers"].values()
                                else "another answer than the first client's" if got["answers"] != first
                                else ""
                            )  # fmt: skip
                        bad += bool(why)
                        print(f"{'FAIL' if why else 'ok  '} {name:<10} {version} {over:<5} {why}", flush=True)
            if bad:
                sys.exit(1)
        finally:
            server.terminate()
            server.wait()
            if install.poll() is None:
                install.kill()


main()
