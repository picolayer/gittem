#!/usr/bin/env python3
"""What an agent puts in its context to read code: gittem's code tools against ripgrep and file reads.

For a repository, it asks three kinds of question and measures what each side returns:
  - show one function:  ripgrep for the definition, then read the file (or a 120-line window),
                        against `read_symbol`;
  - who calls it:       `rg -n -w -C 10 NAME` (each use with the lines around it), against `find_references`;
  - find code by shape: a ripgrep regex an agent would try, against an `ast_search` pattern.

Questions aren't picked by hand. Functions come from the source text with one regex per language
(no tool's index): names of 6 or more characters, defined once, outside tests and vendored code.
A seeded sample is taken from them, sorted by name first so it doesn't depend on file order.
Callers are asked only of functions used in 2 to 40 other files.

Sizes are bytes; tokens are estimated at 4 bytes each. Read-only on the repository. Without
--hub it starts its own hub on --port with a fresh GITTEM_HOME, and stops it at the end.

  python3 perf/ast/bench.py --repo ~/src/django --lang python --out django.json
  python3 perf/ast/bench.py --repo ~/src/django --lang python --hub http://127.0.0.1:7420 --token T --project ID

results.json holds the published run: django (python), docusaurus (typescript), prometheus (go),
tokio (rust) and jellyfin (csharp), each at its pin in bench/features/repos.json.
"""

import argparse
import json
import os
import random
import re
import secrets
import shutil
import subprocess
import tempfile
import time
import urllib.request

SKIP_DIRS = ["node_modules", ".git", "dist", "build", "vendor", "third_party", "target", "testdata", "fixtures"]
RG_EXCLUDES = [a for d in SKIP_DIRS for a in ("-g", f"!{d}")]
TEST_PATH = re.compile(r"(^|/)(tests?|__tests__|spec|testing|benches|examples?)(/|$)|_test\.go$|(^|/)test_[^/]*\.py$|\.(spec|test)\.[jt]sx?$|Tests?\.cs$|Tests?/")

# Per language: ripgrep file type, the definition regex (group "n" is the name), and shape questions:
# (question, ast-grep pattern, ripgrep regex an agent would try instead).
LANGS = {
    "python": ("py", r"^\s*(async\s+)?def\s+(?P<n>[A-Za-z_]\w{5,})\s*\(", [
        ("swallowed exceptions", "try:\n    $$$\nexcept Exception:\n    pass", r"except Exception:"),
        ("naive datetime.now()", "datetime.now()", r"datetime\.now\(\)"),
    ]),
    "go": ("go", r"^func\s+(\([^)]*\)\s*)?(?P<n>[A-Za-z_]\w{5,})\s*[\[(]", [
        ("errors returned unwrapped", "if err != nil { return err }", r"if err != nil"),
        ("goroutines started inline", "go func() { $$$ }()", r"go func\("),
    ]),
    "rust": ("rust", r"^\s*(pub(\([^)]*\))?\s+)?((const|async|unsafe)\s+)*fn\s+(?P<n>[a-z_]\w{5,})", [
        ("unwrap calls", "$X.unwrap()", r"\.unwrap\(\)"),
        ("unsafe blocks", "unsafe { $$$ }", r"unsafe \{"),
    ]),
    "typescript": ("ts", r"^\s*(export\s+)?(default\s+)?(async\s+)?function\s*\*?\s+(?P<n>[A-Za-z_$][\w$]{5,})\s*[<(]", [
        ("effects that run once", "useEffect($F, [])", r"useEffect\("),
        ("JSON round trips", "JSON.parse(JSON.stringify($X))", r"JSON\.parse\("),
    ]),
    "csharp": ("cs", r"^\s*(public|private|protected|internal)\s+((static|async|override|virtual|sealed|abstract|new|partial)\s+)*[\w<>\[\],.?]+\s+(?P<n>[A-Z]\w{5,})\s*[<(]", [
        ("blocking on a task", "$T.Result", r"\.Result\b"),
        ("tasks started with Task.Run", "Task.Run($$$)", r"Task\.Run\("),
    ]),
}


def rg(repo, args):
    t = time.perf_counter()
    out = subprocess.run(["rg", "--no-heading", "-n", *RG_EXCLUDES, *args, "."], cwd=repo, capture_output=True, text=True).stdout
    return out, time.perf_counter() - t


def definition_regex(lang, name=None):
    """The language's definition regex, for any name or for this one."""
    regex = LANGS[lang][1]
    return regex if name is None else re.sub(r"\(\?P<n>[^)]*\)", lambda _: re.escape(name) + r"\b", regex)


def definitions(repo, lang):
    """name -> [(path, line)] for every definition the language's regex finds."""
    out, _ = rg(repo, ["-t", LANGS[lang][0], "-e", definition_regex(lang)])
    pat = re.compile(definition_regex(lang))
    defs = {}
    for l in out.splitlines():
        parts = l.split(":", 2)
        if len(parts) < 3:
            continue
        m = pat.search(parts[2])
        if m:
            defs.setdefault(m.group("n"), []).append((parts[0].removeprefix("./"), int(parts[1])))
    return defs


def files_using(repo, name):
    out, _ = rg(repo, ["-l", "-w", name])
    return {l.removeprefix("./") for l in out.splitlines()}


def pick(repo, lang, n_read, n_callers, seed):
    defs = definitions(repo, lang)
    once = sorted((name, locs[0]) for name, locs in defs.items() if len(locs) == 1 and not TEST_PATH.search(locs[0][0]))
    rnd = random.Random(seed)
    read = rnd.sample(once, min(n_read, len(once)))
    callers, pool = [], once[:]
    rnd.shuffle(pool)
    for name, (path, line) in pool:
        if len(callers) == n_callers:
            break
        others = files_using(repo, name) - {path}
        if 2 <= len(others) <= 40:
            callers.append((name, (path, line), len(others)))
    return read, callers


class Mcp:
    def __init__(self, gm, hub, token, cwd):
        env = dict(os.environ, GITTEM_HUB=hub, GITTEM_TOKEN=token)
        self.p = subprocess.Popen([os.path.abspath(gm), "mcp", "--hub", hub, "--token", token], cwd=cwd, env=env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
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

    def close(self):
        self.p.stdin.close()
        self.p.wait(5)


class Hub:
    """A hub of our own, on a fresh GITTEM_HOME, for one repository."""

    def __init__(self, gm, repo, port):
        self.home = tempfile.mkdtemp(prefix="gm-ast-bench-")
        self.url, self.token = f"http://127.0.0.1:{port}", secrets.token_hex(24)
        env = dict(os.environ, GITTEM_HOME=self.home, GITTEM_DIAGNOSTICS="off", GITTEM_FETCH="off")
        self.log = open(os.path.join(self.home, "hub.log"), "w")
        self.proc = subprocess.Popen([os.path.abspath(gm), "hub", "--listen", f"127.0.0.1:{port}", "--repo", repo, "--token", self.token],
                                     cwd=repo, env=env, stdin=subprocess.DEVNULL, stdout=self.log, stderr=subprocess.STDOUT, start_new_session=True)
        t0 = time.time()
        while time.time() - t0 < 900:
            if self.proc.poll() is not None:
                raise RuntimeError(f"the hub exited; see {self.log.name}")
            try:
                req = urllib.request.Request(self.url + "/api/projects", headers={"Authorization": f"Bearer {self.token}"})
                ps = json.load(urllib.request.urlopen(req, timeout=5)).get("projects") or []
                if ps and ps[0].get("status") == "ready":
                    self.project = ps[0]["id"]
                    return
            except OSError:
                pass
            time.sleep(0.5)
        raise RuntimeError("the hub didn't index within 900 s")

    def stop(self):
        self.proc.terminate()
        try:
            self.proc.wait(8)
        except subprocess.TimeoutExpired:
            self.proc.kill()
        self.log.close()
        shutil.rmtree(self.home, ignore_errors=True)


def tok(n):
    return round(n / 4)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", required=True)
    ap.add_argument("--lang", required=True, choices=sorted(LANGS))
    ap.add_argument("--hub", help="an existing hub; without it, one is started on --port")
    ap.add_argument("--token")
    ap.add_argument("--project", help="the project id on --hub")
    ap.add_argument("--port", type=int, default=7436)
    ap.add_argument("--gm", default=os.path.join(os.path.dirname(__file__), "../../target/release/gm"))
    ap.add_argument("--read", type=int, default=8, help="functions to show")
    ap.add_argument("--callers", type=int, default=6, help="functions to ask the callers of")
    ap.add_argument("--seed", type=int, default=20261220)
    ap.add_argument("--out")
    a = ap.parse_args()
    repo = os.path.abspath(a.repo)
    ftype, _, shapes = LANGS[a.lang]
    read, callers = pick(repo, a.lang, a.read, a.callers, a.seed)
    hub = None
    if a.hub:
        url, token, project = a.hub, a.token, a.project
    else:
        hub = Hub(a.gm, repo, a.port)
        url, token, project = hub.url, hub.token, hub.project
    mcp = Mcp(a.gm, url, token, repo)
    rows = []
    try:
        for name, (path, line) in read:
            # Without gittem: find the definition, then read the whole file, or a 120-line window around it.
            out, t1 = rg(repo, ["-t", ftype, "-e", definition_regex(a.lang, name)])
            t = time.perf_counter()
            with open(os.path.join(repo, path), encoding="utf-8", errors="replace") as f:
                content = f.read()
            t2 = time.perf_counter() - t
            lines = content.splitlines()
            window = "\n".join(lines[max(0, line - 10): line + 110])
            text, dt, err = mcp.tool("read_symbol", {"name": name, "path": path, "project": project})
            rows.append(dict(kind="read", q=f"show {name}", path=path, base_bytes=len(out) + len(content), window_bytes=len(out) + len(window),
                             base_ms=round((t1 + t2) * 1000), base_calls=2, g_bytes=len(text), g_ms=round(dt * 1000), g_calls=1,
                             error=bool(err or "call read_symbol again" in text), g_head=text[:300]))
        for name, (path, line), nfiles in callers:
            out, t1 = rg(repo, ["-w", "-C", "10", name])
            text, dt, err = mcp.tool("find_references", {"name": name, "path": path, "project": project})
            rows.append(dict(kind="callers", q=f"who calls {name}", path=path, files=nfiles, base_bytes=len(out), base_ms=round(t1 * 1000), base_calls=1,
                             g_bytes=len(text), g_ms=round(dt * 1000), g_calls=1, error=bool(err or "call find_references again" in text),
                             g_head=text[:300]))
        for q, pat, regex in shapes:
            out, t1 = rg(repo, ["-t", ftype, "-e", regex])
            # ast_search shows up to 500 matches a page: to get the whole answer, as grep does, page
            # with the offset each answer names, and count every page.
            args = {"pattern": pat, "lang": a.lang, "project": project, "limit": 500}
            text, dt, err = mcp.tool("ast_search", args)
            size, calls, head = len(text), 1, text[:300]
            mm = re.search(r"(\d+) match(?:es)? in (\d+) files?", text)
            while not err and (nxt := re.search(r"pass offset=(\d+)", text.split("\n", 1)[0])):
                text, d2, err = mcp.tool("ast_search", dict(args, offset=int(nxt.group(1))))
                size, calls, dt = size + len(text), calls + 1, dt + d2
            rows.append(dict(kind="search", q=q, pattern=pat, regex=regex, grep_lines=len(out.splitlines()), ast_matches=int(mm.group(1)) if mm else None,
                             base_bytes=len(out), base_ms=round(t1 * 1000), base_calls=1, g_bytes=size, g_ms=round(dt * 1000), g_calls=calls, error=bool(err),
                             g_head=head))
    finally:
        mcp.close()
        if hub:
            hub.stop()

    print(f"{'question':<40} {'without (tok)':>13} {'window':>7} {'gittem':>7} {'ms':>5}  note")
    for r in rows:
        win = tok(r["window_bytes"]) if "window_bytes" in r else ""
        note = f"{r['files']} files" if "files" in r else (f"grep {r['grep_lines']} lines, ast {r['ast_matches']} matches" if r["kind"] == "search" else "")
        flag = " ERROR" if r["error"] else f" {r['g_calls']} pages" if r.get("g_calls", 1) > 1 else ""
        print(f"{r['q'][:40]:<40} {tok(r['base_bytes']):>13} {win:>7} {tok(r['g_bytes']):>7} {r['g_ms']:>5}  {note}{flag}")
    # Totals compare like answers only: a question gittem got wrong, or answered in part, is counted but not summed.
    totals = {}
    for kind in ["read", "callers", "search"]:
        rs = [r for r in rows if r["kind"] == kind]
        if not rs:
            continue
        ok = [r for r in rs if not r["error"]]
        b, g = sum(r["base_bytes"] for r in ok), sum(r["g_bytes"] for r in ok)
        totals[kind] = dict(questions=len(rs), compared=len(ok), base_tokens=tok(b), g_tokens=tok(g), errors=sum(r["error"] for r in rs))
        if kind == "read":
            totals[kind]["window_tokens"] = tok(sum(r["window_bytes"] for r in ok))
        print(f"{kind}: {tok(b)} → {tok(g)} tokens ({(1 - g / b) * 100:.0f}% fewer) over {len(ok)} of {len(rs)} questions" if b else f"{kind}: no grep output")
    if a.out:
        with open(a.out, "w") as f:
            json.dump(dict(repo=os.path.basename(repo), lang=a.lang, seed=a.seed, totals=totals, rows=rows), f, indent=1)


if __name__ == "__main__":
    main()
