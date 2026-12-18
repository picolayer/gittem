#!/usr/bin/env python3
"""Agent-cost benchmark for gittem's code tools vs grep and file reads.

For a fixed set of questions on a repository, it measures what an agent has to put in its context
to answer, and how long the calls take:
  - baseline: what a careful agent does without gittem (ripgrep, then read the file or a window);
  - gittem:   the MCP tool answer (`gm mcp`, through stdio).

Sizes are bytes; tokens are estimated at 4 bytes each. Read-only on the repository.

  python3 perf/ast/bench.py --repo <path> --hub http://127.0.0.1:7420 --token <t> --project <id>
"""

import argparse
import json
import os
import re
import subprocess
import time

# (question, name, path part, kind)
READ = [
    ("python: show _async_engine", "_async_engine", "db/db.py"),
    ("python: show Detector.on_flag", "on_flag", "detect_plunger_anomalies_logic.py"),
    ("ts: show groupRow", "groupRow", "fleetHealthRows.ts"),
    ("ts: show loadShared", "loadShared", "liftStudio/core/store.ts"),
    ("tsx: show LiveDatabase", "LiveDatabase", "SandboxDirectory.tsx"),
    ("c#: show GetFlowCoTimingHistory", "GetFlowCoTimingHistory", "PlungerLiftService.cs"),
    ("c#: show GetModbusNotesValveCommand", "GetModbusNotesValveCommand", "VFDUtils.cs"),
]
CALLERS = [
    ("who calls groupRow", "groupRow", "fleetHealthRows.ts"),
    ("who calls formatDurationFromSeconds", "formatDurationFromSeconds", "formatDateTime.ts"),
    ("who calls _async_engine", "_async_engine", "db/db.py"),
    ("who calls GetFlowCoTimingHistory", "GetFlowCoTimingHistory", "PlungerLiftService.cs"),
    ("who calls binding_problem", "binding_problem", "reflex_dtos.py"),
]
SEARCH = [
    # (question, ast pattern, lang, ripgrep regex an agent would try)
    ("ts: effects that run once", "useEffect($F, [])", "tsx", r"useEffect\("),
    ("python: naive datetime.now()", "datetime.now()", "python", r"datetime\.now\(\)"),
    ("python: swallowed exceptions", "try:\n    $$$\nexcept Exception:\n    pass", "python", r"except Exception:"),
    ("c#: empty catch blocks", "try { $$$ } catch { }", "csharp", r"catch\b"),
]

RG_EXCLUDES = ["-g", "!node_modules", "-g", "!.git", "-g", "!dist", "-g", "!build"]


def rg(repo, args):
    t = time.perf_counter()
    out = subprocess.run(["rg", "--no-heading", "-n", *RG_EXCLUDES, *args, "."], cwd=repo, capture_output=True, text=True).stdout
    return out, time.perf_counter() - t


class Mcp:
    def __init__(self, gm, hub, token, cwd):
        env = dict(os.environ, GITTEM_HUB=hub, GITTEM_TOKEN=token)
        self.p = subprocess.Popen([os.path.abspath(gm), "mcp", "--hub", hub, "--token", token], cwd=cwd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.n = 0
        self.call_raw("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bench", "version": "1"}})

    def call_raw(self, method, params):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        while True:
            m = json.loads(self.p.stdout.readline())
            if m.get("id") == self.n:
                return m

    def tool(self, name, args):
        t = time.perf_counter()
        m = self.call_raw("tools/call", {"name": name, "arguments": args})
        dt = time.perf_counter() - t
        text = "".join(c.get("text", "") for c in m.get("result", {}).get("content", []))
        return text, dt, m.get("result", {}).get("isError", False)


def tok(n):
    return round(n / 4)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", required=True)
    ap.add_argument("--hub", default="http://127.0.0.1:7420")
    ap.add_argument("--token", required=True)
    ap.add_argument("--project", required=True, help="the project id on the hub")
    ap.add_argument("--gm", default=os.path.join(os.path.dirname(__file__), "../../target/release/gm"))
    ap.add_argument("--only-baseline", action="store_true")
    ap.add_argument("--out")
    a = ap.parse_args()
    mcp = None if a.only_baseline else Mcp(a.gm, a.hub, a.token, a.repo)
    rows = []

    def row(kind, q, base_bytes, base_s, base_calls, g_bytes=None, g_s=None, g_calls=None, note=""):
        rows.append(dict(kind=kind, q=q, base_tokens=tok(base_bytes), base_ms=round(base_s * 1000), base_calls=base_calls,
                         g_tokens=None if g_bytes is None else tok(g_bytes), g_ms=None if g_s is None else round(g_s * 1000), g_calls=g_calls, note=note))

    for q, name, part in READ:
        # Baseline: find the definition, then read the whole file (what most agents do), or a window.
        out, t1 = rg(a.repo, ["-e", rf"(def|function|class|const|let|var|async|public|private|protected|internal|static)\s.*\b{name}\b\s*[(=<:]"])
        hits = [l for l in out.splitlines() if part in l] or out.splitlines()[:1]
        path, line = hits[0].split(":")[0:2]
        t = time.perf_counter()
        content = open(os.path.join(a.repo, path), encoding="utf-8", errors="replace").read()
        t2 = time.perf_counter() - t
        lines = content.splitlines()
        window = "\n".join(lines[max(0, int(line) - 10): int(line) + 110])
        base_full = len(out) + len(content)
        if mcp:
            text, dt, err = mcp.tool("read_symbol", {"name": name, "path": part, "project": a.project})
            err = err or "call read_symbol again" in text
            row("read", q, base_full, t1 + t2, 2, len(text), dt, 1, f"or a 120-line window: ~{tok(len(out) + len(window))} tokens, may cut the function" + (" ERROR" if err else ""))
        else:
            row("read", q, base_full, t1 + t2, 2, note=f"window: ~{tok(len(out) + len(window))}")

    for q, name, part in CALLERS:
        out, t1 = rg(a.repo, ["-w", name])
        # An agent then has to read around each hit to know which function it is in: count 20 lines per distinct file.
        files = {l.split(":")[0] for l in out.splitlines()}
        base = len(out) + 20 * 60 * len(files)
        if mcp:
            text, dt, err = mcp.tool("find_references", {"name": name, "path": part, "project": a.project})
            err = err or "call find_references again" in text
            row("callers", q, base, t1, 1 + len(files), len(text), dt, 1, f"{len(out.splitlines())} grep hits in {len(files)} files" + (" ERROR" if err else ""))
        else:
            row("callers", q, base, t1, 1 + len(files), note=f"{len(out.splitlines())} grep hits in {len(files)} files")

    for q, pat, lang, regex in SEARCH:
        out, t1 = rg(a.repo, ["-e", regex, "-t", {"tsx": "ts", "python": "py", "csharp": "cs"}[lang]])
        if mcp:
            text, dt, err = mcp.tool("ast_search", {"pattern": pat, "lang": lang, "project": a.project, "limit": 50})
            mm = re.search(r": (\d+) matches in (\d+) files", text)
            matches = mm.group(1) if mm else "?"
            row("search", q, len(out), t1, 1, len(text), dt, 1, f"grep {len(out.splitlines())} lines; ast {matches} matches" + (" ERROR" if err else ""))
        else:
            row("search", q, len(out), t1, 1, note=f"grep {len(out.splitlines())} lines")

    w = max(len(r["q"]) for r in rows)
    print(f"{'question':<{w}}  {'grep+read tok':>13} {'ms':>6} {'calls':>5}   {'gittem tok':>10} {'ms':>6} {'calls':>5}  note")
    for r in rows:
        g = "" if r["g_tokens"] is None else f"{r['g_tokens']:>10} {r['g_ms']:>6} {r['g_calls']:>5}"
        print(f"{r['q']:<{w}}  {r['base_tokens']:>13} {r['base_ms']:>6} {r['base_calls']:>5}   {g:>23}  {r['note']}")
    if mcp:
        for kind in ["read", "callers", "search"]:
            rs = [r for r in rows if r["kind"] == kind]
            b, g = sum(r["base_tokens"] for r in rs), sum(r["g_tokens"] for r in rs)
            print(f"{kind}: {b} → {g} tokens ({(1 - g / b) * 100:.0f}% fewer); calls {sum(r['base_calls'] for r in rs)} → {sum(r['g_calls'] for r in rs)}")
    if a.out:
        json.dump(rows, open(a.out, "w"), indent=1)


if __name__ == "__main__":
    main()
