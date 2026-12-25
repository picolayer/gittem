#!/usr/bin/env python3
"""bench/features: gittem's features on pinned public repositories in many languages.

Each repository is cloned shallowly at its pin (repos.json) and gets its own throwaway hub, with
its own GITTEM_HOME, on a port from 7440 up. Nothing here runs a repository's own code: no test
suites, no installs, no builds, no language servers (GITTEM_DIAGNOSTICS=off, and references come
from the conflict report, not find_references). The only network use is `git fetch` of the pins
and, for --feature ready/failures, a few read-only GitHub API calls through the hub.

Checks (see README.md for what each one asserts):
  breaks    work that removes a definition other work starts using (AS13)
  effects   real commands from each repository through the `did` hook (AS20)
  latency   index time and context answer times
  own-checks  the repository's own checks (R11): drafted as `kind: command` checks that parse, and run by
            `gm verify --plan`, with the pre-commit hooks when no workflow runs them
  setup     instructions that never load and commit hooks that don't run: each planted fault reported,
            nothing healthy, and every alarm on the repository's own files checked against git
  config    an older gittem's settings files moved into gittem.toml: the same checks find the same things
  rules     a rule switched on with old violations: its count against a scan of our own, recorded, then
            one more, one fewer and a file gone, a typo in its paths and a wrong example
  code      rules about the shape of code, from an sgconfig.yml: the findings of `gm check` against
            `ast-grep scan`'s (when ast-grep is on the PATH), and the time with and without them
  incidents write-ups in three layouts about code the repository has: each lesson on the right code,
            shown when the file is opened, and one that names no code left out
  notes     notes on a pattern, a package, a variable and a table the repository has, against a scan of
            our own: told on opening the files that have them and no others, and the pattern as a check
  dropped   real merged pull requests, judged as they were just before their merge: how many delete or
            rewrite a file their base had changed since they started (the repositories in HISTORY)
  ci        gaps in the repository's own workflows, then four gaps planted in a copy: each must be found
            and nothing else new
  contracts merged commits that touch an OpenAPI, GraphQL or protobuf file, each compared with its
            parent: how many break the contract, against the ones read by hand (contracts.json)
  references  find_references' string uses against a scan of our own, its time, a wrong argument
            refused, check_changes without a checks file, and files a long line used to drop
  migrations  two branches that add a migration after the same one, planted and told to both; nothing
            said of the repository's own history or of timestamped migrations
  generate  two generators planted, one reading the other's output: run in order, only when a
            change needs them, named when stale or edited by hand, the tree put back by a check
  build-caches  the caches of the repository's tools against the files git tracks, and nothing turned on
  ready     whether open pull requests are ready to merge (AS16; GitHub, read-only)
  failures  whether failing tests are the change's (AS12; GitHub Actions, read-only)

Run:
  python3 bench/features/run.py                       # every check on every repository
  python3 bench/features/run.py --repo django --feature breaks
  python3 bench/features/run.py --gm target/release/gm --work /some/scratch/dir
"""
import argparse
import ast
import concurrent.futures
import atexit
import datetime
import hashlib
import json
import os
import random
import re
import secrets
import shlex
import shutil
import signal
import statistics
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
RESULTS = HERE / "results"
FEATURES = ["breaks", "effects", "resources", "latency", "routes", "own-checks", "setup", "rules", "code", "incidents", "notes", "dropped", "ci", "env-import", "references", "deploys", "migrations", "generate", "build-caches", "contracts", "credentials", "snapshots", "similar", "ready", "failures", "config"]
BASE_PORT = 7440
LAST_PORT = 7449

# The languages gittem's code index reads (crates/gm/src/index.rs, Lang::from_path).
INDEXED = {".rs", ".py", ".ts", ".mts", ".cts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".go", ".cs"}
EXT_LANG = {
    ".py": "python", ".rs": "rust", ".go": "go", ".ts": "typescript", ".tsx": "typescript",
    ".js": "javascript", ".jsx": "javascript", ".mjs": "javascript", ".cjs": "javascript",
    ".cs": "csharp", ".java": "java", ".kt": "kotlin", ".rb": "ruby", ".php": "php",
    ".c": "c", ".h": "c", ".cc": "cpp", ".cpp": "cpp", ".swift": "swift",
}
TOP_KINDS = {"function", "class", "struct", "enum", "interface", "trait", "type", "const", "constant", "record"}

_hubs = []
_lock = threading.Lock()


def log(*a):
    with _lock:
        print(time.strftime("%H:%M:%S"), *a, flush=True)


def sh(args, cwd=None, env=None, check=True, timeout=1800, input=None):
    r = subprocess.run(args, cwd=cwd, env=env, input=input, capture_output=True, text=True, timeout=timeout)
    if check and r.returncode != 0:
        raise RuntimeError(f"{' '.join(map(str, args))} (in {cwd}): {r.stderr.strip()[-500:]}")
    return r.stdout


def git(cwd, *args, check=True):
    return sh(["git", "-c", "core.fsmonitor=false", *args], cwd=cwd, check=check)


# ---------------------------------------------------------------------------------------------
# The definitions a diff line removes, read the way the conflict report reads them: the regexes
# are taken from crates/gm/src/hub/conflicts/breaks.rs at run time, so this never drifts.


def _rust_regex(name):
    src = (ROOT / "crates/gm/src/hub/conflicts/breaks.rs").read_text()
    # A raw string, `r"…"` or `r#"…"#`, in the static's own initializer.
    m = re.search(r"static " + name + r":[^;]*?Regex::new\(\s*r(#*)\"(.*?)\"\1\s*,?\s*\)", src, re.S)
    if not m:
        raise SystemExit(f"can't find the {name} regex in breaks.rs")
    return re.compile(m.group(2))


# In the order `defines` in breaks.rs tries them, read from its source: the ones for every
# language (`let any = [...]`), then the ones its `match ext` gives each extension.
_src = (ROOT / "crates/gm/src/hub/conflicts/breaks.rs").read_text()
# `defines` and the `defines_at` it calls, together.
_fn = _src[_src.index("pub fn defines"):]
_fn = _fn[:_fn.index("\n}\n", _fn.index("fn defines_at"))]
_any = re.search(r"let any = \[(.*?)\];", _fn, re.S)
if not _any:
    raise SystemExit("can't find `let any` in breaks.rs defines()")
PATTERNS = [_rust_regex(n) for n in re.findall(r"&(\w+)", _any.group(1))]
BY_EXT = {}
for _exts, _names in re.findall(r'((?:"\w+"\s*\|?\s*)+)=>\s*&\[(.*?)\]', _fn):
    for _e in re.findall(r'"(\w+)"', _exts):
        BY_EXT[_e] = [_rust_regex(n) for n in re.findall(r"&(\w+)", _names)]
if not BY_EXT:
    raise SystemExit("can't find the per-extension patterns in breaks.rs defines()")
_m = re.search(r"const NOT_METHODS: &\[&str\] = &\[(.*?)\];", (ROOT / "crates/gm/src/hub/conflicts/breaks.rs").read_text(), re.S)
if not _m:
    raise SystemExit("can't find NOT_METHODS in breaks.rs")
NOT_METHODS = set(re.findall(r'"(\w+)"', _m.group(1)))
_m = re.search(r"const NOT_NAMES: &\[&str\] = &\[(.*?)\];", _src, re.S)
if not _m:
    raise SystemExit("can't find NOT_NAMES in breaks.rs")
NOT_NAMES = set(re.findall(r'"(\w+)"', _m.group(1)))
# Extensions only their own patterns read: `if !matches!(ext, "c" | "h")` before `let any`.
_m = re.search(r'if !matches!\(ext, ((?:"\w+"\s*\|?\s*)+)\)', _fn)
OWN_ONLY = set(re.findall(r'"(\w+)"', _m.group(1))) if _m else set()


ANNOTATIONS = _rust_regex("ANNOTATIONS")
# Extensions whose lines are read past their leading annotations.
_m = re.search(r'if matches!\(ext, ((?:"\w+"\s*\|?\s*)+)\)\s*&& let Some\(m\) = ANNOTATIONS', _fn)
ANNOTATED = set(re.findall(r'"(\w+)"', _m.group(1))) if _m else set()


GO_CONST_NEXT = _rust_regex("GO_CONST_NEXT")


def top_level(code):
    return bool(code) and (code[0].isalpha() or code[0] in "_$")


def defines_in(path, code, block):
    """`defines_in` in breaks.rs: a line read with the top-level line it's under (`const (`)."""
    name = defines(path, code)
    if name is None and path.endswith(".go") and block.startswith("const"):
        m = GO_CONST_NEXT.search(code)
        name = m and m.group(1)
    return name


def blocks(lines):
    """For each line, the last top-level line before it."""
    out, cur = [], ""
    for l in lines:
        out.append(cur)
        if top_level(l):
            cur = l
    return out


def defines(path, code):
    ext = path.rsplit(".", 1)[-1] if "." in path else ""
    if ext in ANNOTATED:
        m = ANNOTATIONS.match(code)
        if m and m.end() < len(code):
            indent = code[:len(code) - len(code.lstrip())]
            code = indent + code[m.end():]
    if ext not in OWN_ONLY:
        for p in PATTERNS:
            m = p.search(code)
            if m and m.group(1) not in NOT_NAMES:
                return m.group(1)
    for p in BY_EXT.get(ext, []):
        m = p.search(code)
        name = m and next((g for g in m.groups() if g), None)
        if name and name not in NOT_METHODS and name not in NOT_NAMES:
            return name
    return None


# ---------------------------------------------------------------------------------------------
# Repositories


def load_repos():
    d = json.loads((HERE / "repos.json").read_text())
    return {k: v for k, v in d.items() if not k.startswith("_")}


def pristine(work, name, r):
    """A shallow clone at the pin, with origin/<branch> at it. Its origin points at itself, so a
    hub on it (or on a clone of it) never reaches GitHub."""
    d = work / "src" / name
    if (d / ".git").exists() and git(d, "rev-parse", "HEAD", check=False).strip() == r["commit"]:
        return d
    d.mkdir(parents=True, exist_ok=True)
    if not (d / ".git").exists():
        git(d, "init", "-q")
        git(d, "remote", "add", "origin", r["url"])
    git(d, "remote", "set-url", "origin", r["url"])
    log(name, "fetching", r["commit"][:8])
    git(d, "fetch", "-q", "--depth", "1", "origin", r["commit"])
    git(d, "checkout", "-q", "-B", r["branch"], "FETCH_HEAD")
    git(d, "update-ref", f"refs/remotes/origin/{r['branch']}", "FETCH_HEAD")
    git(d, "symbolic-ref", "refs/remotes/origin/HEAD", f"refs/remotes/origin/{r['branch']}")
    git(d, "config", "bench.url", r["url"])
    git(d, "remote", "set-url", "origin", str(d))
    return d


# ---------------------------------------------------------------------------------------------
# A throwaway hub


class Hub:
    def __init__(self, gm, port, repo, home, name, fetch=False):
        self.gm, self.port, self.repo, self.home, self.name = gm, port, Path(repo), Path(home), name
        self.home.mkdir(parents=True, exist_ok=True)
        self.token = secrets.token_hex(24)
        self.url = f"http://127.0.0.1:{port}"
        self.env = dict(os.environ, GITTEM_HOME=str(self.home), GITTEM_DIAGNOSTICS="off",
                        GITTEM_HUB=self.url, GITTEM_TOKEN=self.token)
        if not fetch:
            self.env["GITTEM_FETCH"] = "off"
        self.log_path = self.home.parent / f"hub-{port}.log"
        self.proc = None
        self.project = None

    def start(self, timeout=900):
        t0 = time.time()
        out = open(self.log_path, "w")
        self.proc = subprocess.Popen(
            [self.gm, "hub", "--listen", f"127.0.0.1:{self.port}", "--repo", str(self.repo),
             "--name", self.name, "--token", self.token],
            cwd=self.repo, env=self.env, stdout=out, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
            start_new_session=True)
        with _lock:
            _hubs.append(self)
        while time.time() - t0 < timeout:
            if self.proc.poll() is not None:
                raise RuntimeError(f"hub for {self.name} exited: {self.log_path.read_text()[-800:]}")
            try:
                ps = (self.get("/api/projects") or {}).get("projects") or []
                p = ps[0] if ps else None
                if p and p.get("status") == "ready":
                    self.project = p["id"]
                    self.ready_s = time.time() - t0
                    return self
            except (urllib.error.URLError, ConnectionError, OSError, ValueError):
                pass
            time.sleep(0.5)
        raise RuntimeError(f"hub for {self.name} didn't index within {timeout}s")

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(8)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(5)
        with _lock:
            if self in _hubs:
                _hubs.remove(self)

    def call(self, method, path, params=None, body=None, timeout=120):
        url = self.url + path + ("?" + urllib.parse.urlencode(params) if params else "")
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(url, data=data, method=method)
        req.add_header("Authorization", f"Bearer {self.token}")
        if data:
            req.add_header("content-type", "application/json")
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read()
        return json.loads(raw) if raw else None

    def get(self, route, **params):
        return self.call("GET", route, {k: v for k, v in params.items() if v is not None} or None)

    def post(self, route, body):
        return self.call("POST", route, body=body)

    def hook(self, payload, cwd):
        """`gm context hook` as an agent's hook runs it; returns (additionalContext, seconds)."""
        t0 = time.time()
        r = subprocess.run([self.gm, "context", "hook"], input=json.dumps(payload), cwd=cwd, env=self.env,
                           capture_output=True, text=True, timeout=120)
        dt = time.time() - t0
        out = r.stdout.strip()
        if not out:
            return "", dt
        try:
            v = json.loads(out)
        except ValueError:
            return out, dt
        ctx = (v.get("hookSpecificOutput") or {}).get("additionalContext") or v.get("reason") or ""
        return ctx, dt

    def rss_mb(self):
        try:
            return int(sh(["ps", "-o", "rss=", "-p", str(self.proc.pid)]).strip()) // 1024
        except (RuntimeError, ValueError):
            return None

    def index_line(self):
        m = re.search(r"indexed .*?: (\d+) files, (\d+) symbols in (\d+) ms", self.log_path.read_text())
        return {"files": int(m.group(1)), "symbols": int(m.group(2)), "ms": int(m.group(3))} if m else None


def stop_all(*_):
    for h in list(_hubs):
        h.stop()


atexit.register(stop_all)


def _on_signal(sig, _frame):
    stop_all()
    os._exit(128 + sig)


signal.signal(signal.SIGTERM, _on_signal)
signal.signal(signal.SIGINT, _on_signal)


# ---------------------------------------------------------------------------------------------
# breaks (AS13)

USE_TEMPLATES = {
    "python": ("py", lambda ns: "".join(f"gm_bench_{i} = {n}\n" for i, n in enumerate(ns))),
    "go": ("go", lambda ns: "package gmbench\n\n" + "".join(f"var _ = {n}\n" for n in ns)),
    "rust": ("rs", lambda ns: "fn gm_bench_use() {\n" + "".join(f"    let _ = {n};\n" for n in ns) + "}\n"),
    "typescript": ("ts", lambda ns: "".join(f"export const gmBench{i} = {n};\n" for i, n in enumerate(ns))),
    "javascript": ("js", lambda ns: "".join(f"export const gmBench{i} = {n};\n" for i, n in enumerate(ns))),
    "csharp": ("cs", lambda ns: "class GmBenchUse {\n" + "".join(f"    object x{i} = {n};\n" for i, n in enumerate(ns)) + "}\n"),
}


def sample_symbols(hub, rng, files_max=120):
    files = [f for f in hub.get("/api/code/files", project=hub.project, tests="false") if f.get("symbols")]
    rng.shuffle(files)
    out = []
    for f in files[:files_max]:
        try:
            v = hub.get("/api/code/file", path=f["path"], project=hub.project)
        except urllib.error.HTTPError:
            continue
        lines = v["content"].split("\n")
        under = blocks(lines)
        for s in v["symbols"]:
            a, b = s["line"] - 1, max(s["end_line"], s["line"])
            body = lines[a:b]
            s["detected"] = any(defines_in(f["path"], l, u) == s["name"] for l, u in zip(body, under[a:b]))
            s["on_line"] = defines_in(f["path"], lines[a], under[a]) == s["name"] if s["line"] <= len(lines) else False
            # The declaration, not an annotation or a comment above it.
            decl = next((l for l in body if l.strip() and not l.strip().startswith(("@", "//", "/*", "*", "#["))), "")
            s["text"] = decl.strip()[:120]
            # A constructor is named by its class, whose removal is what breaks callers.
            if s["kind"] == "constructor" or s["name"] == "constructor":
                continue
            out.append(s)
    return files, out


def exact_count(hub, name):
    rows = hub.get("/api/code/symbols", q=name, limit=50, project=hub.project)
    return sum(1 for r in rows if r["name"] == name)


def used_elsewhere(hub, s):
    try:
        v = hub.get(f"/api/code/symbols/{urllib.parse.quote(s['id'], safe='')}", project=hub.project)
    except urllib.error.HTTPError:
        return False
    return any(r["path"] != s["path"] for r in v.get("references", []))


def is_test_path(p):
    return bool(re.search(r"(^|/)(tests?|testing|__tests__|spec|fixtures?|testdata|benches|examples?)(/|$)|_test\.|\.test\.|\.spec\.|test_", p))


def pick(hub, syms, rng, want, tries=60, skip=()):
    """A symbol for the end-to-end check: `want` is 'once' (detected, defined once, used in another
    file), 'common' (detected, defined three times or more) or 'missed' (defined once, used
    elsewhere, but a removal isn't detected)."""
    pool = [s for s in syms if not is_test_path(s["path"])]
    rng.shuffle(pool)
    seen = set(skip)
    for s in pool:
        if tries <= 0:
            break
        if s["name"] in seen:
            continue
        seen.add(s["name"])
        if want == "once" and not (s["detected"] and len(s["name"]) >= 6 and s["kind"] in TOP_KINDS):
            continue
        if want == "common" and not (s["detected"] and len(s["name"]) >= 4):
            continue
        if want == "missed" and not (not s["detected"] and len(s["name"]) >= 6):
            continue
        tries -= 1
        n = exact_count(hub, s["name"])
        if want == "common":
            if n >= 3:
                return s
            continue
        if n == 1 and used_elsewhere(hub, s):
            return s
    return None


def remove_ranges(root, ranges):
    by_file = {}
    for path, a, b in ranges:
        by_file.setdefault(path, []).append((a, b))
    for path, rs in by_file.items():
        p = root / path
        lines = p.read_text().split("\n")
        for a, b in sorted(rs, reverse=True):
            del lines[a - 1: max(a, b)]
        p.write_text("\n".join(lines))


def recognition(syms):
    by = {}
    for s in syms:
        k = (s["lang"], s["kind"])
        t = by.setdefault(k, [0, 0, []])
        t[0] += 1
        t[1] += s["detected"]
        if not s["detected"] and len(t[2]) < 3:
            t[2].append(s["text"])
    return [{"lang": l, "kind": k, "symbols": n, "detected": d, "rate": round(d / n, 3), "missed_examples": ex}
            for (l, k), (n, d, ex) in sorted(by.items(), key=lambda kv: -kv[1][0])]


def check_breaks(gm, work, name, r, port, rng):
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name
    run.mkdir(parents=True, exist_ok=True)
    main = run / "main"
    if not main.exists():
        sh(["git", "clone", "-q", "--shared", str(src), str(main)])
    br = r["branch"]
    for wt, b in (("wt-rm", "gm-rm"), ("wt-use", "gm-use")):
        if not (run / wt).exists():
            git(main, "worktree", "add", "-q", "-b", b, str(run / wt), f"origin/{br}")
    res = {"repo": name}
    hub = Hub(gm, port, main, run / "home", name).start()
    try:
        res["index"] = hub.index_line()
        files, syms = sample_symbols(hub, rng)
        tracked = git(main, "ls-files").split("\n")
        exts = {}
        for f in tracked:
            e = os.path.splitext(f)[1]
            if e in EXT_LANG:
                exts[EXT_LANG[e]] = exts.get(EXT_LANG[e], 0) + 1
        res["source_files"] = exts
        res["indexed_files"] = len(hub.get("/api/code/files", project=hub.project, tests="true"))
        res["recognition"] = recognition(syms)
        res["sampled_symbols"] = len(syms)
        if not syms:
            res["e2e"] = {"skipped": "no indexed symbols: the language isn't in gittem's code index"}
            return res
        # More tries for these: a repository that mirrors its tree (guava's `android/`) defines
        # most names twice.
        once = pick(hub, syms, rng, "once", tries=300)
        once2 = once and pick(hub, syms, rng, "once", tries=300, skip={once["name"]})
        common = pick(hub, syms, rng, "common", skip={once["name"]} if once else ())
        missed = pick(hub, syms, rng, "missed")
        res["picked"] = {k: (v and {kk: v[kk] for kk in ("name", "kind", "path", "line", "end_line", "text")})
                         for k, v in (("once", once), ("once_untracked", once2), ("common", common), ("missed", missed))}
        if not once:
            res["e2e"] = {"skipped": "no detected definition that is defined once and used in another file"}
            return res
        rm, use = run / "wt-rm", run / "wt-use"
        ranges = [(s["path"], s["line"], s["end_line"]) for s in (once, once2, common, missed) if s]
        remove_ranges(rm, ranges)
        lang = once["lang"] if once["lang"] in USE_TEMPLATES else r["lang"]
        ext, tmpl = USE_TEMPLATES.get(lang, ("txt", lambda ns: "".join(f"{n}\n" for n in ns)))
        # Uses as edits to a tracked file (as most changes are), and in a new file nobody added
        # to git yet (as an agent's new module is until it commits).
        touched = {s["path"] for s in (once, once2, common, missed) if s}
        others = [s["path"] for s in syms if s["path"] not in touched and s["lang"] == once["lang"] and not is_test_path(s["path"])]
        others = sorted(set(others))
        host, keep_path = (others[0], others[1]) if len(others) > 1 else (once["path"], once["path"])
        names = [s["name"] for s in (once, common, missed) if s]
        with open(use / host, "a") as f:
            f.write("\n" + tmpl(names).replace("package gmbench\n\n", ""))
        if once2:
            (use / Path(once2["path"]).parent / f"gm_bench_use.{ext}").write_text(tmpl([once2["name"]]))
        # An edit that keeps every definition: a comment line at the end of another file.
        keep = {"path": keep_path}
        with open(use / keep["path"], "a") as f:
            f.write("\n// gm bench: no definition changes here\n" if ext != "py" else "\n# gm bench: no definition changes here\n")
        t0 = time.time()
        found, rep = None, None
        while time.time() - t0 < 240:
            rep = hub.get("/api/conflicts", project=hub.project)
            bs = rep.get("breaks") or []
            if any(b["name"] == once["name"] for b in bs):
                found = time.time() - t0
                break
            time.sleep(2)
        bs = (rep or {}).get("breaks") or []
        if once2 and found is not None and not any(b["name"] == once2["name"] for b in bs):
            time.sleep(10)
            bs = hub.get("/api/conflicts", project=hub.project).get("breaks") or []
        e2e = {
            "flagged": found is not None,
            "seconds": found and round(found, 1),
            "untracked_flagged": None if not once2 else any(b["name"] == once2["name"] for b in bs),
            "breaks": bs[:10],
            "common_not_flagged": None if not common else not any(b["name"] == common["name"] for b in bs),
            "missed_flagged": None if not missed else any(b["name"] == missed["name"] for b in bs),
        }
        # The target branch gains a use after the checkouts branched.
        base_rel = str(Path(once["path"]).parent / f"gm_bench_base_use.{ext}")
        (main / base_rel).write_text(tmpl([once["name"]]))
        git(main, "add", base_rel)
        git(main, "-c", "user.name=gm bench", "-c", "user.email=bench@example.invalid", "commit", "-q", "-m", "bench: use it on the base")
        git(main, "update-ref", f"refs/remotes/origin/{br}", "HEAD")
        time.sleep(1)
        ew = hub.get("/api/code/elsewhere", name=once["name"], path=str(rm), project=hub.project)
        uses = ew.get("uses", [])
        e2e["elsewhere"] = uses
        e2e["elsewhere_worktree"] = any("gm-use" in u["where"] or "wt-use" in u["where"] for u in uses)
        e2e["elsewhere_base"] = any("since you branched" in u["where"] for u in uses)
        payload = {"session_id": f"gmb-{name}-rm", "cwd": str(rm), "hook_event_name": "PostToolUse", "tool_name": "Edit",
                   "tool_input": {"file_path": str(rm / once["path"]), "old_string": "x", "new_string": "y"}}
        ctx, dt = hub.hook(payload, rm)
        line = next((l for l in ctx.split("\n") if "You removed" in l), "")
        e2e["edited_says"] = line[:400]
        e2e["edited_names_it"] = f"`{once['name']}`" in line
        e2e["edited_worktree"] = "gm-use" in line or "wt-use" in line
        e2e["edited_base"] = "since you branched" in line
        e2e["edited_seconds"] = round(dt, 2)
        payload = {"session_id": f"gmb-{name}-use", "cwd": str(use), "hook_event_name": "PostToolUse", "tool_name": "Edit",
                   "tool_input": {"file_path": str(use / keep["path"]), "old_string": "x", "new_string": "y"}}
        ctx2, _ = hub.hook(payload, use)
        e2e["keep_edit_silent"] = "You removed" not in ctx2
        res["e2e"] = e2e
        res["pass"] = bool(e2e["flagged"] and e2e["elsewhere_worktree"] and e2e["elsewhere_base"] and e2e["edited_names_it"]
                           and e2e["keep_edit_silent"] and e2e["common_not_flagged"] is not False)
    finally:
        hub.stop()
    return res


# ---------------------------------------------------------------------------------------------
# effects (AS20)

FENCE = re.compile(r"^```\s*(\w*)\s*$")


def harvest(root, cap=400):
    """Shell commands a developer or an agent would run in this repository."""
    cmds = []

    def add(c, src):
        c = c.strip()
        for p in ("$ ", "% ", "> "):
            if c.startswith(p):
                c = c[len(p):]
        if not c or c.startswith("#") or len(c) > 400 or c in ("|", "\\"):
            return
        cmds.append((c, src))

    for wf in sorted((root / ".github" / "workflows").glob("*.y*ml")):
        lines = wf.read_text(errors="replace").split("\n")
        i = 0
        while i < len(lines):
            m = re.match(r"^(\s*)(?:-\s+)?run:\s*(.*)$", lines[i])
            if not m:
                i += 1
                continue
            ind, rest = len(m.group(1)), m.group(2).strip()
            if rest and rest[0] not in "|>":
                add(rest.strip("'\""), wf.name)
                i += 1
                continue
            i += 1
            buf = ""
            while i < len(lines) and (not lines[i].strip() or len(lines[i]) - len(lines[i].lstrip()) > ind):
                l = lines[i].strip()
                i += 1
                if l.endswith("\\"):
                    buf += l[:-1] + " "
                    continue
                add(buf + l, wf.name)
                buf = ""
    for mk in [root / "Makefile", *sorted(root.glob("*/Makefile"))][:6]:
        if mk.exists():
            for l in mk.read_text(errors="replace").split("\n"):
                if l.startswith("\t"):
                    add(l.strip().lstrip("@-+").strip(), str(mk.relative_to(root)))
    docs = [p for p in root.glob("*.md")] + [p for p in root.glob("docs/*.md")][:20] + [p for p in root.glob(".github/*.md")]
    for md in docs:
        inside, lang, buf = False, "", ""
        for l in md.read_text(errors="replace").split("\n"):
            m = FENCE.match(l.strip())
            if m and not inside:
                inside, lang = True, m.group(1).lower()
                continue
            if l.strip().startswith("```") and inside:
                inside = False
                continue
            if inside and (lang in ("sh", "bash", "shell", "console", "zsh", "shell-session") or (lang == "" and l.lstrip().startswith("$ "))):
                s = l.strip()
                if lang == "console" and not s.startswith("$"):
                    continue
                if s.endswith("\\"):
                    buf += s[:-1] + " "
                    continue
                add(buf + s, str(md.relative_to(root)))
                buf = ""
    pj = root / "package.json"
    if pj.exists():
        try:
            for k, v in (json.loads(pj.read_text()).get("scripts") or {}).items():
                add(v, f"package.json:{k}")
        except ValueError:
            pass
    seen, out = set(), []
    for c, s in cmds:
        if c not in seen:
            seen.add(c)
            out.append((c, s))
    return out[:cap]


# What a person would call lasting, by eye: used only to list possible misses and false alarms
# for a human to judge, never to score.
LASTING = re.compile(
    r"\b(docker(-compose)?\s+(run|compose\s+up|up)\b.*(\s-d\b|--detach)|docker\s+compose\s+up\s+.*-d|podman\s+run\b.*-d\b|"
    r"npm\s+(i|install)\s+(-g|--global)|pnpm\s+(add|install)\s+-g|yarn\s+global\s+add|cargo\s+install\b|go\s+install\b|"
    r"brew\s+install|pipx\s+install|uv\s+tool\s+install|gem\s+install|apt(-get)?\s+install|dnf\s+install|"
    r"kubectl\s+(apply|create)|helm\s+(install|upgrade)|kind\s+create|minikube\s+start|terraform\s+apply|"
    r"gh\s+(pr|issue|release)\s+create|gh\s+release\s+upload|createdb\b|CREATE\s+DATABASE|systemctl\s+(start|enable)|"
    r"launchctl\s+load|crontab\b|nohup\b|--daemonize\s+yes|aws\s+s3\s+(cp|sync|mb)|npm\s+publish|cargo\s+publish|twine\s+upload|"
    r"docker\s+push|docker\s+login|git\s+push)", re.I)
LOCAL = re.compile(r"^(npm\s+(ci|install|i)(\s|$)(?!.*-g)|pnpm\s+install|yarn(\s+install)?$|pip\s+install|python\s+-m\s+pip\s+install|"
                   r"cargo\s+(build|test|check|clippy|fmt)|go\s+(build|test|vet)|make\b|pytest|tox\b)", re.I)


# What these commands print when they succeed, for the effects only their output shows: a
# pushed branch is new only if git says so, and a pull request's number is in its URL.
SAMPLE_OUTPUT = [
    (re.compile(r"\bgh\s+pr\s+create\b"), "https://github.com/example/repo/pull/123\n"),
    (re.compile(r"\bgh\s+issue\s+create\b"), "https://github.com/example/repo/issues/45\n"),
    (re.compile(r"\bgh\s+release\s+create\b"), "https://github.com/example/repo/releases/tag/v1.2.3\n"),
    (re.compile(r"\bgit\s+push\b(?!.*--delete)"), "To github.com:example/repo.git\n * [new branch]      work -> work\n"),
]


def sample_output(cmd):
    return "".join(o for rx, o in SAMPLE_OUTPUT if rx.search(cmd))


def check_effects(gm, work, name, r, port):
    src = pristine(work, name, r)
    cmds = harvest(src)
    home = work / "run" / STAMP / name / "fx-home"
    res = {"repo": name, "commands": len(cmds)}
    hub = Hub(gm, port, src, home, name + "-fx").start()
    try:
        for i, (c, s) in enumerate(cmds):
            payload = {"session_id": f"gmfx-{i}", "cwd": str(src), "hook_event_name": "PostToolUse", "tool_name": "Bash",
                       "tool_input": {"command": c}, "tool_response": {"stdout": sample_output(c), "stderr": "", "interrupted": False}}
            hub.hook(payload, src)
        got = hub.get("/api/effects", project=hub.project, all="true", limit=5000)
        flagged = {}
        for e in got.get("effects", []):
            i = int(e["session"].split("-")[-1])
            flagged.setdefault(i, []).append({"kind": e["kind"], "what": e["what"][:160], "undo": e.get("undo")})
        rows = []
        for i, (c, s) in enumerate(cmds):
            fl = flagged.get(i, [])
            rows.append({"command": c, "source": s, "effects": fl, "sample_output": bool(sample_output(c)),
                         "looks_lasting": bool(LASTING.search(c)), "looks_local": bool(LOCAL.search(c))})
        kinds = {}
        for fl in flagged.values():
            for e in fl:
                kinds[e["kind"]] = kinds.get(e["kind"], 0) + 1
        res.update({
            "flagged_commands": sum(1 for x in rows if x["effects"]),
            "kinds": kinds,
            "flagged": [x for x in rows if x["effects"]],
            "possible_misses": [x for x in rows if x["looks_lasting"] and not x["effects"]],
            "possible_false_alarms": [x for x in rows if x["looks_local"] and x["effects"]],
        })
    finally:
        hub.stop()
    return res


# ---------------------------------------------------------------------------------------------
# resources on demand (C12)

# What a person would say needs a container engine, by eye: used only to list possible misses and
# false alarms for a human to judge, never to score.
ENGINE = re.compile(r"(^|[;&|(!]\s*|\b(sudo|exec|time|nohup|xargs|if|then|do|while|until)\s+|\b[A-Z_][A-Z0-9_]*=\S*\s+)"
                    r"(docker(-compose)?|podman(-compose)?|kind|k3d|tilt|skaffold|devcontainer|earthly|dagger)"
                    r"\s+(?!(--version|version|--help|help|-h|-v|context|login|logout)\b)[\w-]")


def check_resources(gm, work, name, r, port):
    """Each harvested command through the pre-tool hook, as an agent would run it, on a hub whose
    `docker` resource is a fake engine (a file): which commands take a lease on it, and what the hook
    costs with and without a need. The check never starts, stops or reads a real engine."""
    src = pristine(work, name, r)
    cmds = harvest(src)
    home = work / "run" / STAMP / name / "rs-home"
    home.mkdir(parents=True, exist_ok=True)
    up = home / "engine-up"
    (home / "gittem.toml").write_text(
        "[resources.docker]\n"
        'title = "Fake engine"\n'
        'manage = "auto"\n'
        f"""start = "touch '{up}'"\n"""
        f"""stop = "rm -f '{up}'"\n"""
        f"""ready = "test -f '{up}'"\n"""
        'list = "true"\n'
        "[resources.podman]\n"
        'manage = "never"\n')
    res = {"repo": name, "commands": len(cmds)}
    hub = Hub(gm, port, src, home, name + "-rs").start()
    try:
        secs, first_note = {}, None
        for i, (c, _) in enumerate(cmds):
            payload = {"session_id": f"gmrs-{i}", "cwd": str(src), "hook_event_name": "PreToolUse", "tool_name": "Bash",
                       "tool_input": {"command": c}}
            ctx, secs[i] = hub.hook(payload, src)
            if first_note is None and "Fake engine" in ctx:
                first_note = ctx[:200]
        got = hub.get("/api/resources")
        d = next((x for x in got.get("resources", []) if x["name"] == "docker"), None)
        if d is None:
            raise RuntimeError(f"the fake docker resource isn't listed: {got.get('config_error') or got.get('text')}")
        if "Fake engine" not in d["title"]:
            raise RuntimeError(f"the hub's docker resource is `{d['title']}`, not the fake one")
        leased = {int(l["owner"].split("-")[-1]) for l in d["leases"] if l["owner"].startswith("gmrs-")}
        rows = [{"command": c, "source": s, "needs": i in leased, "looks": bool(ENGINE.search(c))} for i, (c, s) in enumerate(cmds)]
        ms = lambda ids: [secs[i] * 1000 for i in ids]
        with_need, without = ms(leased), ms(set(secs) - leased)
        summary = lambda xs: {"p50": round(pct(xs, 0.5)), "max": round(max(xs))} if xs else None
        res.update({
            "needing": len(leased),
            "started": up.exists() if leased else None,
            "first_note": first_note,
            "hook_ms_need": summary(with_need),
            "hook_ms_none": summary(without),
            "recognized": [x for x in rows if x["needs"]],
            "possible_misses": [x for x in rows if x["looks"] and not x["needs"]],
            "possible_false_alarms": [x for x in rows if x["needs"] and not x["looks"]],
        })
    finally:
        hub.stop()
    return res


# ---------------------------------------------------------------------------------------------
# latency


def pct(xs, p):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(round(p * (len(xs) - 1))))] if xs else None


def check_latency(gm, work, name, r, port, rng):
    src = pristine(work, name, r)
    # The other checks edit and restore files here, which leaves the index's stat data stale, and
    # gittem's reads take no optional locks, so every diff would hash those files again (1.9 s on
    # django). A person's own `git status` keeps their index fresh; do what it would.
    git(src, "update-index", "-q", "--refresh", check=False)
    home = work / "run" / STAMP / name / "lat-home"
    t0 = time.time()
    hub = Hub(gm, port, src, home, name + "-lat").start(timeout=1800)
    res = {"repo": name, "ready_s": round(time.time() - t0, 1)}
    try:
        res["index"] = hub.index_line()
        res["rss_mb"] = hub.rss_mb()
        files = [f["path"] for f in hub.get("/api/code/files", project=hub.project, tests="false") if f.get("symbols")]
        rng.shuffle(files)
        files = files[:8]
        ask = lambda body: hub.post("/api/context", dict(body, cwd=str(src), agent="claude"))
        sess = f"lat-{name}"
        res["session_start_ms"] = ask({"moment": "session_start", "session": sess})["ms"]
        first, again = [], []
        for f in files:
            first.append(ask({"moment": "edited", "session": sess, "path": f})["ms"])
        for f in files:
            again.append(ask({"moment": "edited", "session": sess, "path": f})["ms"])
        res["edited_first_ms"] = {"p50": pct(first, .5), "max": max(first) if first else None, "all": first}
        res["edited_again_ms"] = {"p50": pct(again, .5), "max": max(again) if again else None, "all": again}
        res["stop_ms"] = ask({"moment": "stop", "session": sess})["ms"]
        t1 = time.time()
        rep = None
        while time.time() - t1 < 300:
            rep = hub.get("/api/conflicts", project=hub.project, summary="true")
            if rep.get("computed_at"):
                break
            time.sleep(1)
        res["conflicts_first_s"] = round(time.time() - t1, 1)
        res["rss_mb_after"] = hub.rss_mb()
        worst = max(first + again) if first else None
        res["pass"] = None if worst is None else worst < 100
    finally:
        hub.stop()
    return res


# ---------------------------------------------------------------------------------------------
# references: string uses, nested callers, wrong arguments, check_changes without config


INDEXED = {".py", ".rs", ".go", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".cs"}
SKIP_GLOBS = (".lock", ".min.js", ".map", ".svg", "package-lock.json", "npm-shrinkwrap.json", "pnpm-lock.yaml", "go.sum")


OUTSIDE = {**{e: "template" for e in "html htm jinja jinja2 j2 hbs handlebars mustache njk liquid erb twig tmpl tpl gotmpl ejs pug cshtml razor".split()},
           **{e: "config" for e in "yaml yml toml ini cfg conf json jsonc json5 properties env xml csproj plist".split()},
           "sql": "SQL", **{e: "docs" for e in "md mdx rst txt adoc".split()}}
GENERATED_NAMES = (".Designer.cs", "ModelSnapshot.cs", ".g.cs", ".g.i.cs", ".generated.cs", ".Generated.cs", ".pb.go", "_pb2.py", "_pb2_grpc.py")


def generated(rel, text):
    """The index's rule for generated code: by name, or a header in the first 8 lines."""
    parts = rel.split("/")
    if rel.endswith(GENERATED_NAMES) or "generated" in parts or "__generated__" in parts:
        return True
    if "Migrations" in parts and rel.endswith(".cs") and parts[-1][:1].isdigit():
        return True
    head = text.split("\n", 8)[:8]
    return any("<auto-generated" in l or "@generated" in l or ("Code generated" in l and "DO NOT EDIT" in l) for l in head)


def naming(src, name):
    """Lines of tracked files that name `name`, as find_references sorts them, from a scan of our
    own: `strings`, a string literal that is the name, alone or ending a dotted path, in code;
    `outside`, the name as a word in templates, config and SQL."""
    pat = re.compile(r"""["'`]([A-Za-z0-9_$]+[.:#/])*""" + re.escape(name) + r"""["'`]""")
    word = re.compile(r"(^|[^A-Za-z0-9_$])" + re.escape(name) + r"($|[^A-Za-z0-9_$])")
    # Outside code a hyphen joins words into one name (`normalize-url`).
    alone = re.compile(r"(^|[^A-Za-z0-9_$-])" + re.escape(name) + r"($|[^A-Za-z0-9_$-])")
    n = {"strings": 0, "outside": 0}
    files = [f for f in git(src, "ls-files", "-z").split("\0") if f and not f.endswith(SKIP_GLOBS)]
    # Files `.gitattributes` marks `-diff` are binary to `git grep -I`, as they are to gm.
    attrs = subprocess.run(["git", "check-attr", "-z", "--stdin", "diff"], cwd=src, input="\0".join(files),
                           capture_output=True, text=True).stdout.split("\0")
    nodiff = {attrs[i] for i in range(0, len(attrs) - 2, 3) if attrs[i + 2] == "unset"}
    for rel in files:
        if rel in nodiff:
            continue
        try:
            raw = (src / rel).read_bytes()
        except OSError:
            continue
        if b"\0" in raw[:8000] or name.encode() not in raw:
            continue
        text = raw.decode("utf-8", "replace")
        if generated(rel, text):
            continue
        kind = OUTSIDE.get(rel.rsplit("/", 1)[-1].lower().rsplit(".", 1)[-1]) if "." in rel.rsplit("/", 1)[-1] else None
        if kind == "docs":
            continue
        lines = text.split("\n")
        if kind:
            n["outside"] += sum(1 for line in lines if alone.search(line))
        else:
            n["strings"] += sum(1 for line in lines if word.search(line) and pat.search(line))
    return n


def section_count(text, header):
    """How many lines an answer's section lists: the lines shown, plus the `… N more lines` it
    counts, or the `N lines` it gives instead of listing them."""
    m = re.search(re.escape(header) + r"[^\n]*\n(.*?)(?:\n\n|\nNot covered:|\Z)", text, re.S)
    if not m:
        return 0
    body = m.group(1)
    more = re.search(r"(?:… )?(\d+) (?:more )?lines \(", body)
    shown = sum(1 for l in body.splitlines() if re.match(r"\s+\d+\t", l))
    if more and "more" not in more.group(0):
        return int(more.group(1))
    return shown + (int(more.group(1)) if more else 0)


def long_line_files(src):
    """Files of the index's languages with a line over 2,000 characters: all of them were left
    out as minified before; now only JavaScript and TypeScript made mostly of such lines are."""
    out = []
    for rel in git(src, "ls-files", "-z").split("\0"):
        if Path(rel).suffix not in INDEXED:
            continue
        try:
            text = (src / rel).read_text(errors="replace")
        except OSError:
            continue
        if any(len(l) > 2000 for l in text.splitlines()):
            out.append(rel)
    return out


def check_references(gm, work, name, r, port, rng):
    src = pristine(work, name, r)
    home = work / "run" / STAMP / name / "refs-home"
    hub = Hub(gm, port, src, home, name + "-refs").start(timeout=1800)
    res = {"repo": name}
    tool = lambda *a: subprocess.run([gm, "tool", *a], cwd=src, env=hub.env, capture_output=True, text=True, timeout=300)
    try:
        _, syms = sample_symbols(hub, rng, files_max=60)
        cands = [s for s in syms if s["kind"] in ("function", "method") and len(s["name"]) >= 6 and s.get("detected")
                 and not is_test_path(s["path"])]
        rng.shuffle(cands)
        rows = []
        for s in cands:
            if len(rows) >= 6:
                break
            if exact_count(hub, s["name"]) != 1:
                continue
            t0 = time.time()
            out = tool("find_references", f"name={s['name']}", f"path={s['path']}")
            dt = time.time() - t0
            text = out.stdout
            truth = naming(src, s["name"])
            nested = sorted({g for g in re.findall(r"^  in (\S+)$", text, re.M) if "." in g})
            rows.append({"name": s["name"], "path": s["path"], "s": round(dt, 2), "ok": out.returncode == 0,
                         "strings": section_count(text, "Named in strings, not calls"), "strings_scan": truth["strings"],
                         "outside": section_count(text, "Named outside code"), "outside_scan": truth["outside"],
                         "nested_callers": nested[:4], "error": out.stderr.strip()[-300:] if out.returncode else None})
        res["calls"] = rows
        bad = tool("why", "path=README.md")
        res["wrong_argument_refused"] = bad.returncode != 0 and "doesn't take `path`" in (bad.stderr + bad.stdout)
        chk = tool("check_changes")
        try:
            v = json.loads(chk.stdout)
        except ValueError:
            v = {}
        res["check_changes"] = {"ok": v.get("ok", "?"), "repository_checks": [c["name"] for c in v.get("repository_checks") or []]}
        summ = hub.get("/api/code/summary", project=hub.project)
        res["minified_now"] = (summ.get("unparsed") or {}).get("minified", 0)
        res["long_line_files"] = len(long_line_files(src))
        times = [x["s"] for x in rows]
        res["p50_s"] = pct(times, .5) if times else None
        # No function defined once to ask about (guava mirrors its tree): no verdict.
        res["pass"] = None if not rows else all(x["ok"] and x["strings"] == x["strings_scan"] and x["outside"] == x["outside_scan"] for x in rows) \
            and res["wrong_argument_refused"] and res["check_changes"]["ok"] in (None, True, False) \
            and (res["check_changes"]["ok"] is not True)
    finally:
        hub.stop()
    return res


# ---------------------------------------------------------------------------------------------
# ready (AS16) and failures (AS12): the current default branch, read from GitHub


# ---------------------------------------------------------------------------------------------
# routes


# A route each repository is known to serve, from reading its code: found, or the check fails.
KNOWN_ROUTES = {
    "prometheus": "http:GET /query",
    "jellyfin": "http:GET /auth/keys",
    "kubernetes": "http:ANY /metrics",
    "spring-petclinic": "http:GET /owners/new",
}

SAMPLE_DIRS = {"example", "examples", "sample", "samples"}


def gm_commit(gm):
    """The gittem commit the binary was built from, when it's this checkout's build: HEAD, with
    `+` when the working tree had changes (`history.py` dates the rest)."""
    if not str(gm).startswith(str(ROOT)):
        return None
    head = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"], capture_output=True, text=True).stdout.strip()
    dirty = subprocess.run(["git", "-C", str(ROOT), "status", "--porcelain", "--untracked-files=no"],
                           capture_output=True, text=True).stdout.strip()
    return (head + ("+" if dirty else "")) or None


def _json_docs(out):
    """The JSON documents `gm index` prints one after another."""
    dec, i, docs = json.JSONDecoder(), 0, []
    while i < len(out):
        while i < len(out) and out[i].isspace():
            i += 1
        if i < len(out):
            o, i = dec.raw_decode(out, i)
            docs.append(o)
    return docs


CODE_EXT = (".py", ".ts", ".tsx", ".js", ".go", ".rs", ".cs", ".java", ".kt", ".rb", ".php", ".c")


def check_deploys(gm, work, name, r, rng):
    """`gm deploy --affected` (I9): for up to four deployables, an edit to one of its own code
    files lists it as changed and no other one as changed; what the edit reaches through calls
    or the build is counted."""
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name / "deploys"
    if not run.exists():
        sh(["git", "clone", "-q", "--shared", str(src), str(run)])
        git(run, "update-ref", f"refs/remotes/origin/{r['branch']}", "HEAD")
    home = work / "run" / STAMP / name / "deploys-home"
    home.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, GITTEM_HOME=str(home), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off",
               GITTEM_DIAGNOSTICS="off")
    units = (_json_docs(sh([gm, "index", "--services", str(run)], env=env))[-1].get("units") or [])
    tracked = git(run, "ls-files").split("\n")
    cands = []
    for u in units:
        if u["kind"] in ("database", "cache", "queue", "container"):
            continue
        if u["kind"] == "lambda":
            files = [u["root"]] if u["root"] in tracked else []
        else:
            pre = u["root"] + "/" if u["root"] else None
            # A file in a deeper deployable's folder is that one's.
            deeper = [x["root"] + "/" for x in units if x is not u and x["kind"] != "lambda" and pre
                      and x["root"].startswith(pre)]
            files = [f for f in tracked if pre and f.startswith(pre) and f.endswith(CODE_EXT) and not is_test_path(f)
                     and not any(f.startswith(d) for d in deeper)]
        if files:
            cands.append((u, files))
    rng.shuffle(cands)
    rows = []
    for u, files in cands[:4]:
        f = rng.choice(files)
        path = run / f
        before = path.read_bytes()
        try:
            path.write_bytes(before + b"\n")
            t0 = time.time()
            out = sh([gm, "deploy", "--affected", "--json"], cwd=run, env=env)
            secs = round(time.time() - t0, 2)
        finally:
            path.write_bytes(before)
        d = json.loads(out)
        changed = [x["id"] for x in d if x["why"] == "changed"]
        rows.append({
            "unit": u["name"], "kind": u["kind"], "file": f, "secs": secs,
            "listed": u["id"] in changed, "others_changed": [c for c in changed if c != u["id"]],
            "uses": sum(1 for x in d if x["why"] == "uses"), "includes": sum(1 for x in d if x["why"] == "includes"),
        })
    return {
        "repo": name, "units": len(units), "rows": rows,
        "pass": all(x["listed"] and not x["others_changed"] for x in rows),
    }


def check_routes(gm, work, name, r):
    """The HTTP routes the contracts pass reads: how many, from which files, and none from a test,
    fixture or example."""
    src = pristine(work, name, r)
    home = work / "run" / STAMP / name / "routes-home"
    home.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, GITTEM_HOME=str(home), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off",
               GITTEM_DIAGNOSTICS="off")
    out = sh([gm, "index", "--contracts", str(src)], env=env)
    dec, i, docs = json.JSONDecoder(), 0, []
    while i < len(out):
        while i < len(out) and out[i].isspace():
            i += 1
        if i < len(out):
            o, i = dec.raw_decode(out, i)
            docs.append(o)
    c = docs[-1]
    routes = [p for ps in (c.get("providers") or {}).values() for p in ps if p["key"].startswith("http:")]
    files = {}
    for p in routes:
        files[p["path"]] = files.get(p["path"], 0) + 1
    by_lang = {}
    for p in routes:
        ext = p["path"].rsplit(".", 1)[-1]
        by_lang[ext] = by_lang.get(ext, 0) + 1
    # A JVM package path (`src/main/java/org/acme/samples/…`) names no folders of the project.
    misplaced = [p["path"] for p in routes
                 if is_test_path(p["path"]) or SAMPLE_DIRS & set(p["path"].split("src/main/")[0].lower().split("/"))]
    keys = {p["key"] for p in routes}
    known = KNOWN_ROUTES.get(name)
    return {
        "repo": name,
        "routes": len(routes),
        "by_lang": by_lang,
        "files": sorted(files.items(), key=lambda kv: -kv[1])[:5],
        "examples": [(p["key"], p["path"], p["symbol"]) for p in routes[:5]],
        "build_ms": (c.get("stats") or {}).get("build_ms"),
        "misplaced": misplaced[:10],
        "known": known,
        "known_found": None if known is None else known in keys,
        "pass": not misplaced and (known is None or known in keys),
    }


HOOKS_RUN = re.compile(r"\b(pre-commit|prek) run\b")


def check_own_checks(gm, work, name, r):
    """The checks a repository already runs (R11): `gm check` without a checks file drafts a
    `kind: command` check for each, the drafts parse, and after a one-line change `gm verify --plan`
    runs the pre-commit hooks when no workflow does, then each pasted draft once."""
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name / "own-checks"
    if run.exists():
        shutil.rmtree(run)
    run.mkdir(parents=True)
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off",
               GITTEM_DIAGNOSTICS="off", RUST_LOG="warn")
    co = run / "co"
    sh(["git", "clone", "-q", "--shared", str(src), str(co)])
    files = git(co, "ls-files").splitlines()
    changed = next((f for f in files if f.lower() == "readme.md"), None) or next(f for f in files if f.endswith((".md", ".txt")))
    git(co, "checkout", "-q", "-b", "gm-own")
    with open(co / changed, "a") as fh:
        fh.write("\n")
    git(co, "-c", "user.name=gm bench", "-c", "user.email=bench@example.invalid", "commit", "-q", "-am", "bench: a change")

    def as_json(args):
        out = sh([gm, *args], cwd=co, env=env, check=False)
        return json.loads(out[out.index("{"):])

    def plan():
        t0 = time.time()
        p = as_json(["verify", "--plan", "--json", "--base", "HEAD~1"])
        return p, round((time.time() - t0) * 1000)

    drafts = as_json(["check", "--json"]).get("existing") or []
    p0, ms0 = plan()
    has_hooks = any((co / f).is_file() for f in (".pre-commit-config.yaml", ".pre-commit-config.yml"))
    hook_step = [s for s in p0["steps"] if s["workflow"].startswith(".pre-commit-config")]
    ci_hooks = [s for s in p0["steps"] if not s["workflow"].startswith(".pre-commit-config")
                and HOOKS_RUN.search(s.get("command") or "")]
    (co / "gittem.toml").write_text("\n".join(d["toml"] for d in drafts))
    rep = as_json(["check", "--json"])
    parsed = [c for c in rep.get("checks", []) if c.get("kind") == "command"]
    p1, ms1 = plan()
    own = [s for s in p1["steps"] if s["workflow"] == "gittem.toml"]
    ci_cmds = {(s.get("command") or "").strip() for s in p1["steps"] if s["workflow"] != "gittem.toml"}
    ids = [d["toml"].splitlines()[1].removeprefix('id = "').rstrip('"') for d in drafts]
    not_run = [i for i, d in zip(ids, drafts) if i not in {s["job"] for s in own} and d["run"] not in ci_cmds]
    twice = any(HOOKS_RUN.search(s.get("command") or "") for s in own) and any(
        s["workflow"].startswith(".pre-commit-config") for s in p1["steps"])
    hooks_ok = not has_hooks or bool(hook_step) or bool(ci_hooks)
    return {
        "repo": name,
        "found": [d["name"] for d in drafts],
        "parse_errors": len(rep.get("parse_errors") or []),
        "parsed": len(parsed),
        "run": len(own),
        "not_run": not_run,
        "pre_commit": None if not has_hooks else ("CI runs them" if ci_hooks else ("added" if hook_step else "missing")),
        "hooks_twice": twice,
        "plan_ms": [ms0, ms1],
        "pass": not rep.get("parse_errors") and len(parsed) == len(drafts) and not not_run and hooks_ok and not twice,
    }


def check_setup(gm, work, name, r):
    """Setup that has silently stopped working. On the repository as it is, a path an alarm says no
    file matches must match none for git either. Then four faults and their healthy twins are
    planted: only the faults may be reported."""
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name / "setup"
    run.mkdir(parents=True, exist_ok=True)
    co = run / "co"
    sh(["git", "clone", "-q", "--shared", str(src), str(co)])
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off",
               GITTEM_DIAGNOSTICS="off", RUST_LOG="warn")

    def report():
        out = sh([gm, "context", "check", "--json", str(co)], env=env, check=False)
        return json.loads(out[out.index("{"):])["findings"]

    git(co, "config", "core.hooksPath", ".git/hooks")
    before = report()
    wrong = []
    for f in before:
        if "no file matches" in f["title"]:
            for x in f["rules"]:
                g = x["text"].lstrip("/")
                g = g if "/" in x["text"] else f"**/{g}"
                if git(co, "ls-files", "--", f":(glob){f['scope'] + '/' if f['scope'] else ''}{g}").strip():
                    wrong.append(f"{f['title']}: {x['text']}")
    real = next(p for p in git(co, "ls-files").splitlines() if "/" in p and not p.startswith("."))
    folder = real.split("/")[0]
    plant = {
        ".claude/rules/gm-dead.md": '---\npaths:\n  - "gm-no-such-folder/**"\n---\n- Keep it small.\n',
        ".claude/rules/gm-live.md": f'---\npaths:\n  - "{folder}/**"\n---\n- Keep it small.\n',
        ".claude/rules/gm-globs.md": f"---\nglobs: {folder}/**\n---\n- Keep it small.\n",
        ".cursor/rules/gm-globs.mdc": f"---\nglobs: {folder}/**\n---\n- Keep it small.\n",
    }
    # Some repositories ignore these folders, and a rule git ignores is a person's own.
    with open(co / ".gitignore", "a") as fh:
        fh.write("\n!.claude\n!.claude/**\n!.cursor\n!.cursor/**\n")
    for p, text in plant.items():
        (co / p).parent.mkdir(parents=True, exist_ok=True)
        (co / p).write_text(text)
    git(co, "config", "core.hooksPath", "gm-no-such-hooks")
    after = report()
    git(co, "config", "core.hooksPath", ".git/hooks")
    (co / ".git/hooks").mkdir(exist_ok=True)
    for h in ("pre-commit", "commit-msg", "pre-push", "prepare-commit-msg", "post-checkout", "post-merge", "post-commit", "post-rewrite", "pre-rebase"):
        f = co / ".git/hooks" / h
        f.write_text("#!/bin/sh\n")
        f.chmod(0o755)
    healthy = report()
    mine = sorted(f["title"] for f in after if "gm-" in f["title"])
    want = [".claude/rules/gm-dead.md never loads", ".claude/rules/gm-globs.md sets `globs`", "git runs no hooks here"]
    return {
        "repo": name,
        "own": [f["title"] for f in before],
        "wrong": wrong,
        "planted": len(want),
        "reported": sum(1 for w in want if any(t.startswith(w) for t in mine)),
        "extra": [t for t in mine if not any(t.startswith(w) for w in want)] + [f["title"] for f in healthy if f["kind"] == "hooks"],
        "pass": not wrong and len(mine) == len(want) and all(any(t.startswith(w) for t in mine) for w in want)
        and not any(f["kind"] == "hooks" for f in healthy),
    }


# A file that marks each tool `gm cache builds` knows.
CACHE_MARKS = {
    "sccache": r"Cargo\.toml", "ccache": r"CMakeLists\.txt", "go": r"go\.mod", "gradle": r"gradlew|settings\.gradle(\.kts)?",
    "maven": r"pom\.xml", "nuget": r".*\.(cs|fs|vb)proj", "bazel": r"MODULE\.bazel|WORKSPACE(\.bazel)?",
    "turborepo": r"turbo\.jsonc?", "nx": r"nx\.json", "pnpm": r"pnpm-lock\.yaml", "npm": r"package-lock\.json",
    "yarn": r"yarn\.lock", "bun": r"bun\.lockb?", "uv": r"uv\.lock",
}
CACHE_SKIP = {"vendor", "third_party", "third-party", "testdata", "fixtures", "test-fixtures", "__fixtures__", "__tests__"}


def check_build_caches(gm, work, name, r):
    """The caches `gm cache builds` lists: one for every tool whose files git tracks, none for
    another, advice exactly where a cache isn't shared, and nothing written or turned on."""
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name / "build-caches"
    co = run / "co"
    run.mkdir(parents=True, exist_ok=True)
    sh(["git", "clone", "-q", "--shared", str(src), str(co)])
    user = run / "user"
    user.mkdir()
    env = dict(os.environ, HOME=str(user), GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", RUST_LOG="warn")
    for k in ("RUSTC_WRAPPER", "TURBO_CACHE_DIR", "NX_CACHE_DIRECTORY", "UV_NO_CACHE"):
        env.pop(k, None)
    t0 = time.time()
    caches = json.loads(sh([gm, "cache", "builds", "--json"], cwd=co, env=env))["caches"]
    ms = round((time.time() - t0) * 1000)
    files = [f.split("/") for f in git(co, "ls-files").splitlines()]
    files = [f[-1] for f in files if not CACHE_SKIP & set(f)]
    want = sorted(t for t, rx in CACHE_MARKS.items() if any(re.fullmatch(rx, f) for f in files))
    got = sorted(c["tool"] for c in caches)
    advice = [c["tool"] for c in caches if bool(c.get("fix")) == (c["state"] == "on")]
    left = git(co, "status", "--porcelain").strip() or (run / "home/build-cache").exists()
    return {
        "repo": name, "tools": {c["tool"]: c["state"] for c in caches}, "missing": sorted(set(want) - set(got)),
        "extra": sorted(set(got) - set(want)), "advice_wrong": advice, "left_something": bool(left), "ms": ms,
        "pass": want == got and not advice and not left,
    }


def check_code(gm, work, name, r):
    """The rules of code-rules.yml as a repository's own sgconfig.yml: what `gm check --all` finds, and
    what `ast-grep scan` does, outside the folders gm never checks. Times are medians of three."""
    run = work / "run" / STAMP / name / "code"
    run.mkdir(parents=True, exist_ok=True)
    co = run / "co"
    sh(["git", "clone", "-q", "--shared", str(pristine(work, name, r)), str(co)])
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")

    def check():
        outs = [json.loads(sh([gm, "check", "--all", "--json", "--repo", str(co)], env=env, check=False)) for _ in range(3)]
        return outs[0], statistics.median(o["duration_ms"] for o in outs)

    # One rule that looks at no file's text: what walking the tree costs.
    cfg = co / "gittem.toml"
    cfg.write_text("[[checks]]\nid = 'gm-none'\nkind = 'forbid_file'\npaths = 'gm-no-such-file'\n")
    _, without = check()
    (co / "gm-rules").mkdir()
    shutil.copy(HERE / "code-rules.yml", co / "gm-rules" / "rules.yml")
    (co / "sgconfig.yml").write_text("ruleDirs: [gm-rules]\n")
    out, ms = check()
    code = [c for c in out["checks"] if c["kind"] == "code"]
    row = {"repo": name, "rules": len(code), "findings": sum(c["violation_count"] for c in code), "ms_without": without, "ms": ms,
           "errors": out["parse_errors"] + [n for n in out.get("notes", []) if "not run here" in n], "scan": None, "scan_ms": None, "differ": []}
    tool = shutil.which("ast-grep")
    if tool:
        times = []
        for _ in range(3):
            t = time.time()
            raw = subprocess.run([tool, "scan", "--json=compact"], cwd=co, capture_output=True, text=True).stdout
            times.append((time.time() - t) * 1000)
        skip = {"node_modules", "target", "dist", "build", "vendor", ".venv", "venv", "__pycache__"}
        want = {}
        for m in json.loads(raw):
            if not skip & set(m["file"].split("/")[:-1]) and (co / m["file"]).stat().st_size <= 2_000_000:
                want.setdefault(m["ruleId"], []).append((m["file"], m["range"]["start"]["line"] + 1))
        for c in code:
            theirs = sorted(want.get(c["id"], []))
            ours = sorted((v["path"], v["line"]) for v in c["violations"])
            if c["violation_count"] > len(ours):  # a report lists the first 200: count the rest
                row["differ"] += [f"{c['id']}: {c['violation_count']} and {len(theirs)}"] * abs(c["violation_count"] - len(theirs))
            else:
                row["differ"] += [f"{c['id']} {p}:{n}" for p, n in sorted(set(theirs) ^ set(ours))]
        row["scan"], row["scan_ms"] = sum(map(len, want.values())), statistics.median(times)
    row["pass"] = not row["errors"] and not row["differ"]
    shutil.rmtree(co, ignore_errors=True)
    return row


DEFS = {".py": r"^def ([a-z]\w{5,})\(", ".go": r"^func ([A-Za-z]\w{5,})\(", ".rs": r"^(?:pub )?fn ([a-z]\w{5,})\(",
        ".ts": r"^export function ([a-z]\w{5,})\(", ".js": r"^(?:export )?function ([a-z]\w{5,})\(", ".c": r"^(?:static )?\w+ \*?([a-z]\w{5,})\(",
        ".rb": r"^\s+def ([a-z]\w{5,})", ".php": r"^\s+public function ([a-z]\w{5,})\(", ".cs": r"^\s+public \w+ ([A-Z]\w{5,})\(",
        ".java": r"^\s+(?:public|private|static) (?:static )?\w+ ([a-z]\w{5,})\(", ".kt": r"^\s*(?:public )?fun ([a-z]\w{5,})\("}


def check_incidents(gm, work, name, r, port, rng):
    """Write-ups about code the repository has, in three layouts: a function named in a section on
    lessons, a file named under labels in bold, and a fix linked by its pull request. Each lesson must
    land on that code and be shown when the file is opened; one that names no code must be left out."""
    run = work / "run" / STAMP / name / "incidents"
    run.mkdir(parents=True, exist_ok=True)
    co = run / "co"
    sh(["git", "clone", "-q", "--shared", str(pristine(work, name, r)), str(co)])
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")
    skip = re.compile(r"(^|/)(tests?|testing|testdata|spec|__tests__|fixtures?|examples?|docs?|docs_src|vendor|node_modules|dist|build|target|benches|benchmarks?|third_party|generated)(/|$)|test|spec|\.d\.ts$|\.min\.|generated", re.I)
    code = [f for f in git(co, "ls-files").splitlines() if Path(f).suffix in DEFS and not skip.search(f) and not (co / f).is_symlink() and 200 < (co / f).stat().st_size < 60_000]
    rng.shuffle(code)
    # A function whose name is written with a capital or an underscore and defined once.
    named = None
    for f in code[:400]:
        for m in re.finditer(DEFS[Path(f).suffix], (co / f).read_text(errors="replace"), re.M):
            w = m[1]
            if ("_" in w.strip("_") or re.search(r"[a-z][A-Z]", w)) and len(git(co, "grep", "-lw", "-e", w, "--", *{f"*{s}" for s in DEFS}, check=False).splitlines()) == 1:
                named = (f, w)
                break
        if named:
            break
    # With its folder: a bare `index.js` can be any of several, and is rightly not guessed.
    others = [f for f in code if "/" in f and (not named or f != named[0])]
    if not named or len(others) < 2:
        return {"repo": name, "right": 0, "of": 0, "wrong": [], "shown": 0, "opened": 0, "ms": 0, "pass": True, "note": "no function to name"}
    by_path, by_fix = others[:2]
    d = co / "docs" / "incidents"
    d.mkdir(parents=True, exist_ok=True)
    (d / "gm-a.md").write_text(f"# Orders were lost\n\n## Impact\n\nTen orders.\n\n## Root causes\n\nA retry ran `{named[1]}` twice.\n\n"
                               "## Lessons learned\n\n### What went well\n\n- Alerts fired.\n\n### What went wrong\n\n- Make retries safe.\n")
    (d / "gm-b.md").write_text(f"---\ntitle: Slow start\ndate: 2026-01-02\n---\n\n**Root cause:** a cold cache.\n\n**Prevention:** Warm the cache first.\n\nSee {by_path}.\n")
    (d / "gm-c.md").write_text("# Stuck jobs\n\n## Action items\n\n- [x] Give jobs a time limit\n\n## Resolution\n\nFixed in #987654.\n")
    (d / "gm-d.md").write_text("# Power cut\n\n## Prevention\n\nBuy a battery.\n")
    with open(co / by_fix, "a") as f:
        f.write("\n")
    git(co, "add", "-A")
    git(co, "-c", "user.name=gm", "-c", "user.email=gm@localhost", "-c", "commit.gpgsign=false", "commit", "-qm", "Limit jobs (#987654)", "--no-verify")
    t = time.time()
    out = sh([gm, "notes", "import", "--from", "incidents", "docs/incidents", "--repo", str(co)], env=env, check=False)
    ms = (time.time() - t) * 1000
    want = {"gm-a.md": f"{named[0]}#", "gm-b.md": by_path, "gm-c.md": by_fix}
    wrong = []
    for f, a in want.items():
        m = re.search(rf"on `([^`]+)`, from incident:docs/incidents/{f}", out)
        if not m or not (m[1] == a or a.endswith("#") and m[1].startswith(a) and m[1].endswith(named[1])):
            wrong.append(f"{f}: {m[1] if m else 'not imported'}, not {a}")
    if "skipped docs/incidents/gm-d.md" not in out:
        wrong.append("gm-d.md wasn't skipped")
    again = sh([gm, "notes", "import", "--from", "incidents", "docs/incidents", "--repo", str(co)], env=env, check=False)
    if "Imported 0" not in again:
        wrong.append("imported twice")
    # Opening each file, twice in a session: the lesson the first time only.
    shown = 0
    hub = Hub(gm, port, co, run / "home", name + "-inc").start(timeout=1800)
    try:
        for f in (named[0], by_path, by_fix):
            ask = {"moment": "read", "cwd": str(co), "path": str(co / f), "session": "gm-incidents", "agent": "claude"}
            asked = [hub.post("/api/context", ask) for _ in range(2)]
            shown += [any(i["key"].startswith("note:") for i in a["items"]) for a in asked] == [True, False]
    finally:
        hub.stop()
    shutil.rmtree(co, ignore_errors=True)
    return {"repo": name, "right": 4 - len(wrong), "of": 4, "wrong": wrong, "shown": shown, "opened": 3, "ms": ms, "pass": not wrong and shown == 3}


# How code names a package it imports and a variable it reads, strictly: what a note on one must reach.
IMPORTS = {".py": r"^(?:from|import) ([a-z]\w{2,})", ".ts": r"from ['\"]([a-z@][\w@/.-]{2,})['\"]", ".go": r"^\s+\"([a-z][\w.-]+\.\w+/[\w./-]+)\"",
           ".rs": r"^use ([a-z]\w{2,})::", ".rb": r"^require ['\"]([a-z][\w-]{2,})['\"]"}
IMPORTS.update({".tsx": IMPORTS[".ts"], ".js": IMPORTS[".ts"], ".jsx": IMPORTS[".ts"]})
READS = re.compile(r"""(?:process\.env\.|os\.environ(?:\.get\(|\[)['"]|os\.getenv\(['"]|os\.Getenv\("|env::var\("|ENV(?:\.fetch\(|\[)['"])([A-Z][A-Z0-9_]{4,})\b""")
TABLES = re.compile(r"""(?:^|\n)\s*(?:create_table ["':](?=\w+["',\s])|CREATE TABLE (?:IF NOT EXISTS )?["`]?(?=\w+["`]?\s*\())([a-z]\w{3,})""")


def check_notes(gm, work, name, r, port, rng):
    """A note on a pattern, and on a package, a variable and a table the repository has. Each is
    picked by a scan of our own, whose files must be told it when opened, and files that don't have
    the name must not. The pattern's count, and what breaks the check made of it, must be the scan's."""
    run = work / "run" / STAMP / name / "notes"
    run.mkdir(parents=True, exist_ok=True)
    co = run / "co"
    sh(["git", "clone", "-q", "--shared", str(pristine(work, name, r)), str(co)])
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")
    text = {}
    for f in git(co, "ls-files", "-z").split("\0"):
        if f and (co / f).is_file() and not (co / f).is_symlink() and (co / f).stat().st_size <= 512 * 1024:
            try:
                text[f] = (co / f).read_bytes().decode()
            except UnicodeDecodeError:
                pass
    wrong, picked, told, asked, quiet, silent = [], [], 0, 0, 0, 0

    def files(rx, exts):
        """For each name the expression catches, the files it's caught in."""
        by = {}
        for f, t in text.items():
            if not exts or Path(f).suffix in exts:
                for m in (rx or re.compile(IMPORTS[Path(f).suffix], re.M)).finditer(t):
                    by.setdefault(m[1], set()).add(f)
        return by

    listed = "\n".join(t for f, t in text.items() if re.search(r"(^|/)(package\.json|pyproject\.toml|Cargo\.toml|go\.mod|Gemfile|requirements\.txt)$", f))
    deps = {k: v for k, v in files(None, set(IMPORTS)).items() if 2 <= len(v) and re.search(rf"[\"'\s]{re.escape(k)}[\"'\s=<>~]", listed)}
    code = {".py", ".ts", ".tsx", ".js", ".jsx", ".go", ".rs", ".rb"}
    todo = next((w for w in ("TODO", "FIXME", "deprecated", "Copyright") if 1 <= sum(w in t for t in text.values()) <= 200), None)
    wants = [("text: " + todo, {f for f, t in text.items() if todo in t}, todo)] if todo else []
    for kind, by in (("dep", deps), ("env", files(READS, code)), ("table", files(TABLES, code | {".sql"}))):
        if by:
            k = rng.choice(sorted(by))
            wants.append((f"{kind}:{k}", by[k], k))
    ms = []
    for anchor, _, _ in wants:
        t = time.time()
        out = sh([gm, "notes", "add", anchor, "-m", f"gm-bench {anchor}", "--repo", str(co)], env=env, check=False)
        ms.append((time.time() - t) * 1000)
        if "note on" not in out:
            wrong.append(f"{anchor} wasn't found")
        picked.append(anchor)
    if todo:
        lines = sum(todo in l for t in text.values() for l in t.splitlines())
        n = re.search(r"(\d+) places? in", sh([gm, "notes", "add", f"text: {todo}", "--dry-run", "--repo", str(co)], env=env, check=False))
        if not n or int(n[1]) != lines:
            wrong.append(f"{todo}: {n[1] if n else 'no'} places, the scan has {lines}")
        note = next(p.stem for p in (co / ".gittem/notes").glob("*.md") if f"gm-bench text: {todo}" in p.read_text())
        chk = json.loads(sh([gm, "notes", "to-check", note, "--write", "--json", "--repo", str(co)], env=env))
        # A check leaves out folders such as `vendor` and `build`, which a note doesn't.
        if not 0 <= lines - chk["violations"] <= max(3, lines // 3):
            wrong.append(f"the check finds {chk['violations']} of {lines}")
        if "1 skipped" not in sh([gm, "check", "--all", "--repo", str(co)], env=env, check=False):
            wrong.append("the check was on")
    hub = Hub(gm, port, co, run / "home", name + "-notes").start(timeout=1800)
    ready = 0
    try:
        def shown(f, anchor, n=[0]):
            n[0] += 1
            a = hub.post("/api/context", {"moment": "read", "cwd": str(co), "path": str(co / f), "session": f"gm-notes-{n[0]}", "agent": "claude"})
            return f"gm-bench {anchor}" in json.dumps(a["items"])
        for anchor, want, word in wants:
            some = rng.sample(sorted(want), min(6, len(want)))
            t = time.time()
            # The hub looks for packages, variables and tables in the background.
            while not shown(some[0], anchor) and time.time() - t < 60:
                time.sleep(0.5)
            ready = max(ready, time.time() - t)
            missed = [f for f in some if not shown(f, anchor)]
            without = [f for f, x in text.items() if Path(f).suffix in code and word.lower() not in x.lower() and word.replace("-", "_").lower() not in x.lower()]
            others = rng.sample(without, min(3, len(without))) if not anchor.startswith("table:") else []
            loud = [f for f in others if shown(f, anchor)]
            asked, told = asked + len(some), told + len(some) - len(missed)
            quiet, silent = quiet + len(others), silent + len(others) - len(loud)
            wrong += [f"{anchor} not told in {f}" for f in missed] + [f"{anchor} told in {f}" for f in loud]
    finally:
        hub.stop()
    shutil.rmtree(co, ignore_errors=True)
    return {"repo": name, "anchors": picked, "told": told, "asked": asked, "silent": silent, "quiet": quiet, "ready_s": round(ready, 1),
            "ms": statistics.median(ms) if ms else 0, "wrong": wrong, "pass": bool(wants) and not wrong}


def check_rules(gm, work, name, r):
    """A rule about code that is there (`TODO` and `FIXME`), switched on as an error. Its count must be
    a scan's own; recorded, the repository passes; one more and one fewer both fail, in that file."""
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name / "rules"
    run.mkdir(parents=True, exist_ok=True)
    co = run / "co"
    sh(["git", "clone", "-q", "--shared", str(src), str(co)])
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")
    cfg = co / "gittem.toml"
    rule = ("[[checks]]\nid = 'gm-todo'\nkind = 'forbid_pattern'\npattern = '\\b(TODO|FIXME)\\b'\ninvalid = 'x // TODO'\nvalid = 'todos'\n"
            "[[checks]]\nid = 'gm-pair'\nkind = 'change_together'\nwhen = { added = 'gm-new/*.gmx' }\nrequire = 'gm-new/undo/{name}'\n"
            "[[checks]]\nid = 'gm-typo'\nkind = 'max_lines'\nmax = 1\npaths = 'gm-no-such-folder/**'\n")
    cfg.write_text(rule)
    ms = []

    def check():
        out = json.loads(sh([gm, "check", "--all", "--json", "--repo", str(co)], env=env, check=False))
        ms.append(out["duration_ms"])
        return {c["id"]: c for c in out["checks"]}

    def record(*a):
        return sh([gm, "check", "--repo", str(co), "--record", "gm-todo", *a], env=env, check=False)

    first = check()
    want = {}
    skip = {"node_modules", "target", "dist", "build", "vendor", ".venv", "venv", "__pycache__"}
    # What a check leaves out by design: committed though .gitignore names it, and over 2 MB.
    ignored = set(git(co, "ls-files", "-z", "-c", "-i", "--exclude-standard").split("\0"))
    if (co / ".ignore").exists():
        ignored |= set(git(co, "ls-files", "-z", "-c", "-i", "-X", ".ignore").split("\0"))
    for p in git(co, "ls-files", "-z").split("\0"):
        f = co / p
        if not p or p in ignored or f.is_symlink() or not f.is_file() or f.stat().st_size > 2_000_000 or skip & set(p.split("/")[:-1]):
            continue
        b = f.read_bytes()
        if b"\0" in b[:8192] or not re.search(rb"TODO|FIXME", b):
            continue
        n = sum(1 for l in b.decode("utf-8", "replace").split("\n") if re.search(r"\b(TODO|FIXME)\b", l))
        if n:
            want[p] = n
    known = co / ".gittem" / "known" / "gm-todo.txt"
    record()
    got = {}
    if known.exists():
        got = {l.split(" ", 1)[1]: int(l.split(" ", 1)[0]) for l in known.read_text().splitlines() if l and l[0] != "#"}
    differ = sorted(k for k in set(want) | set(got) if want.get(k) != got.get(k))
    steps = {"recorded passes": check()["gm-todo"]["status"] == "pass",
             "typo named": "checks nothing" in " ".join(first["gm-typo"].get("idle", []))}
    if got:
        p = next(iter(sorted(got)))
        f, text = co / p, (co / p).read_bytes()
        f.write_bytes(text + b"\nTODO\n")
        c = check()["gm-todo"]
        steps["one more fails"] = c["status"] == "fail" and {v["path"] for v in c["violations"]} == {p}
        f.write_bytes(re.sub(rb"\b(TODO|FIXME)\b", b"DONE", text))
        c = check()["gm-todo"]
        steps["fewer fails"] = c["status"] == "fail" and [v["path"] for v in c["violations"]] == [p]
        record("--shrink")
        c = check()["gm-todo"]
        steps["shrunk passes"] = c["status"] == "pass" and c.get("known", 0) == sum(got.values()) - got[p]
    cfg.write_text(rule.replace("invalid = 'x // TODO'", "invalid = 'x // LATER'"))
    c = check()["gm-todo"]
    steps["wrong example fails"] = c["status"] == "fail" and "invalid" in c["violations"][0]["message"]
    # What a change brings along: quiet until a new file comes alone, and again once it has its pair.
    def pair():
        return next(c for c in json.loads(sh([gm, "check", "--json", "--base", "HEAD", "--repo", str(co)], env=env, check=False))["checks"]
                    if c["id"] == "gm-pair")["status"]
    pairs = [pair()]
    for p in ("gm-new/a.gmx", "gm-new/undo/a.gmx"):
        (co / p).parent.mkdir(parents=True, exist_ok=True)
        (co / p).write_text("select 1;\n")
        pairs.append(pair())
    steps["a new file needs its pair"] = pairs == ["pass", "fail", "pass"]
    shutil.rmtree(co, ignore_errors=True)
    return {"repo": name, "violations": sum(got.values()), "files": len(got), "scan": sum(want.values()), "differ": differ[:20],
            "steps": steps, "ms": max(ms), "pass": not differ and all(steps.values())}


# Repositories that merge pull requests with merge commits, cloned with their history for `dropped`.
HISTORY = ["nest", "sinatra", "okhttp", "jellyfin", "prometheus"]


def takes_out(src, m):
    """Files the branch merged by `m` deletes or rewrites half of, and its base changed since the
    branch started: worked out with plain git, apart from gm. None when there's no branch to judge."""
    base, tip = git(src, "rev-parse", f"{m}^1", f"{m}^2").split()
    mb = git(src, "merge-base", base, tip, check=False).strip()
    own = git(src, "rev-list", "--first-parent", tip, "--not", base).split()
    if not mb or not own:
        return None
    fork = git(src, "rev-parse", f"{own[-1]}^1", check=False).strip()
    lost = {}
    for line in git(src, "diff", "--numstat", "-M", mb, tip).splitlines():
        _, gone, path = line.split("\t", 2)
        if gone.isdigit() and "=>" not in path:
            lost[path] = int(gone)
    deleted = set(git(src, "diff", "--name-only", "--diff-filter=D", "-M", mb, tip).splitlines())
    theirs = set(git(src, "diff", "--name-only", "--diff-filter=AM", "--no-renames", fork, base).splitlines())
    out = set()
    for f in theirs & (deleted | {f for f, n in lost.items() if n >= 10}):
        if f in deleted or lost[f] * 2 >= len(git(src, "show", f"{mb}:{f}").splitlines()):
            out.add(f)
    return out


def check_dropped(gm, work, name, r, merges=700, recent=40):
    """The last merged branches, as they were just before their merge. Plain git says which of them
    take out files their base had changed; gm is asked about all of those and the most recent others,
    and must name the same files (lockfiles and generated files aside)."""
    src = work / "history" / name
    if not src.exists():
        src.parent.mkdir(parents=True, exist_ok=True)
        sh(["git", "clone", "-q", "--bare", "--single-branch", r["url"], str(src)])
    ms = git(src, "rev-list", "--first-parent", "--merges", "-n", str(merges), "HEAD").split()
    with concurrent.futures.ThreadPoolExecutor(4) as ex:
        found = {m: f for m, f in zip(ms, ex.map(lambda m: takes_out(src, m), ms)) if f is not None}
    run = work / "run" / STAMP / name / "dropped"
    run.mkdir(parents=True, exist_ok=True)
    co = run / "co"
    # The index only: what isn't written to disk counts as unchanged.
    sh(["git", "clone", "-q", "--shared", "--no-checkout", str(src), str(co)])
    git(co, "sparse-checkout", "set", "--no-cone", "/gm-nothing")
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")
    files, wrong, missed, took = [], [], [], []
    ask = [m for i, m in enumerate(found) if found[m] or i < recent]
    for m in ask:
        base, tip = git(co, "rev-parse", f"{m}^1", f"{m}^2").split()
        git(co, "checkout", "-q", "--detach", tip)
        t = time.time()
        d = json.loads(sh([gm, "base", base, "--json", "--repo", str(co)], env=env, check=False))["dropped"] or {"files": []}
        took.append((time.time() - t) * 1000)
        for f in d["files"]:
            row = {"merge": m[:10], "path": f["path"], "how": f["how"], "lines_gone": f["lines_gone"], "lines": f["lines"], "commits": f["commits"][:2]}
            (files if f["path"] in found[m] or f.get("now") else wrong).append(row)
        named = {f["path"] for f in d["files"]}
        missed += [{"merge": m[:10], "path": p} for p in sorted(found[m] - named) if not re.search(r"(\.lock|-lock\.(json|yaml)|go\.sum)$", p)]
    shutil.rmtree(co, ignore_errors=True)
    return {"repo": name, "branches": len(found), "asked": len(ask), "flagged": len({f["merge"] for f in files}), "files": files, "wrong": wrong,
            "missed": missed, "ms": statistics.median(took) if took else 0, "pass": bool(ask) and not wrong and not missed}


# Repositories with database migrations: Django's, which name their parents, and Rails' and Laravel's,
# which run in any order.
MIGRATIONS = ["django", "celery", "mastodon", "koel"]
STAMPED = re.compile(r"(^|/)(db/(post_)?migrate|migrations)/(\d{14}|\d{4}_\d\d_\d\d_\d{6})_\w+\.(rb|php)$")


def django_leaves(root, folder, files):
    """The migrations of one folder nothing in it comes after, read apart from gm. Python's own
    parser finds `dependencies` and `replaces`."""
    after, replaced = set(), set()
    for f in files:
        for n in ast.walk(ast.parse((root / f).read_text())):
            if isinstance(n, ast.Assign) and getattr(n.targets[0], "id", "") in ("dependencies", "replaces"):
                names = {e.elts[1].value for e in getattr(n.value, "elts", []) if isinstance(e, ast.Tuple) and isinstance(e.elts[1], ast.Constant)}
                (after if n.targets[0].id == "dependencies" else replaced).update(names)
    return sorted(Path(f).stem for f in files if Path(f).stem not in after | replaced)


def check_migrations(gm, work, name, r, port):
    """The last migration of every folder is taken out of the base and added back by a branch, as
    each once was: `gm base` may only name folders that have two ends at the pin. Then three
    worktrees add one each: two after the same one, one elsewhere."""
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name / "migrations"
    run.mkdir(parents=True, exist_ok=True)
    main = run / "main"
    sh(["git", "clone", "-q", "--shared", str(src), str(main)])
    ident = ["-c", "user.name=gm bench", "-c", "user.email=bench@example.invalid"]
    folders = {}
    for f in git(main, "ls-files").splitlines():
        django = re.search(r"/migrations/\d{4}_\w+\.py$", f)
        if (django and "class Migration" in (main / f).read_text(errors="replace")) or STAMPED.search(f):
            folders.setdefault(str(Path(f).parent), []).append(f)
    named = {d for d, fs in folders.items() if fs[0].endswith(".py")}
    leaves = {d: django_leaves(main, d, folders[d]) for d in named}
    git(main, "checkout", "-q", "-b", "gm-before")
    git(main, "rm", "-q", *[sorted(fs)[-1] for fs in folders.values()])
    git(main, *ident, "commit", "-q", "-m", "bench: before the last migrations")
    git(main, "checkout", "-q", "-b", "gm-after")
    git(main, "checkout", f"origin/{r['branch']}", "--", ".")
    git(main, *ident, "commit", "-q", "-m", "bench: the last migrations")
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")
    t = time.time()
    said = json.loads(sh([gm, "base", "gm-before", "--json", "--repo", str(main)], env=env))["migrations"]
    res = {"repo": name, "folders": len(folders), "migrations": sum(map(len, folders.values())), "ms": (time.time() - t) * 1000,
           "said": [f["mine"] for f in said], "wrong": [f["mine"] for f in said if len(leaves.get(str(Path(f["mine"]).parent), [])) < 2]}
    git(main, "checkout", "-q", r["branch"])
    single = sorted(d for d, l in leaves.items() if len(l) == 1)
    new = {}
    if single:
        # An app's own label can differ from its folder: take it from a migration that names one.
        text = lambda d, dep: f"from django.db import migrations\n\n\nclass Migration(migrations.Migration):\n\n    dependencies = [({Path(d).parent.name!r}, {dep!r})]\n    operations = []\n"
        d = single[0]
        for wt in ("a", "b"):
            new[wt] = (f"{d}/0999_gm_bench_{wt}.py", text(d, leaves[d][0]))
        other = single[-1]
        new["c"] = (f"{other}/0998_gm_bench_c.py", text(other, leaves[other][0]) if other != d else "")
    else:
        d = sorted(folders)[0]
        ext = Path(folders[d][0]).suffix
        for i, wt in enumerate("abc"):
            stamp = f"2027_01_0{i + 1}_000000" if ext == ".php" else f"2027010{i + 1}000000"
            new[wt] = (f"{d}/{stamp}_gm_bench_{wt}{ext}", "# gm bench\n")
    for wt, (f, body) in new.items():
        git(main, "worktree", "add", "-q", "-b", f"gm-{wt}", str(run / wt), f"origin/{r['branch']}")
        if body:
            (run / wt / f).write_text(body)
            # celery ignores files whose names start with a digit; its own migration was forced in too.
            git(run / wt, "add", "-f", f)
    hub = Hub(gm, port, main, run / "hub", name).start()
    try:
        t0, rep = time.time(), {}
        # All three compared, whatever is found.
        while time.time() - t0 < 180 and sum(1 for w in rep.get("work", []) if w["files"]) < sum(1 for _, b in new.values() if b):
            time.sleep(2)
            rep = hub.get("/api/conflicts", project=hub.project)
        found = rep.get("migrations", [])
        res["planted"] = bool(single)
        res["found"] = [[c["for_a"]["mine"], c["for_a"]["theirs"]] for c in found]
        told = 0
        for me, them in (("a", "b"), ("b", "a")):
            ctx, _ = hub.hook({"session_id": f"gmb-{me}", "cwd": str(run / me), "hook_event_name": "PostToolUse", "tool_name": "Edit",
                               "tool_input": {"file_path": str(run / me / new[me][0]), "old_string": "x", "new_string": "y"}}, run / me)
            told += f"0999_gm_bench_{them}\")" in ctx
        res["told"] = told
    finally:
        hub.stop()
    pair = [{new["a"][0], new["b"][0]}] if single else []
    res["pass"] = not res["wrong"] and [set(x) for x in res["found"]] == pair and told == (2 if single else 0)
    return res


GENERATE = ["django", "gin", "vite", "mastodon", "vscode"]
GENERATORS = """[generate]
detect = false
[[generate.generators]]
name = "contents"
run = "sort gm-bench/names.txt > gm-bench/contents.md"
inputs = ["gm-bench/names.txt"]
outputs = ["gm-bench/contents.md"]
[[generate.generators]]
name = "names"
run = "grep -v '^#' README* | wc -l | tr -d ' ' > gm-bench/names.txt; ls README* >> gm-bench/names.txt"
inputs = ["README*"]
outputs = ["gm-bench/names.txt"]
"""


OLD_SETTINGS = {
    "project.yaml": "# Ours.\nversion: 1\nname: bench\nbranches:\n  keep_current: [release/*] # besides main\n",
    "checks.yaml": """version: 1
checks:
  # What is left to do.
  - id: gm-todo
    description: 'No "TODO" left'
    kind: forbid_pattern
    pattern: '\\b(TODO|FIXME)\\b'
    severity: warn
  - id: gm-long
    description: Files stay short
    kind: max_lines
    max: 1500
    except: ['**/*.lock', '**/*.json']
""",
    "worktrees.yaml": "trash_days: 5\nsteps:\n  - name: hello\n    run: |\n      echo one\n      echo two\n",
}


def check_config(gm, work, name, r):
    """The files of an older gittem, moved into `gittem.toml`: the same checks find the same things
    before and after, every comment is there, and nothing is left or unread."""
    co = work / "run" / STAMP / name / "config" / "co"
    co.parent.mkdir(parents=True, exist_ok=True)
    sh(["git", "clone", "-q", "--shared", str(pristine(work, name, r)), str(co)])
    env = dict(os.environ, GITTEM_HOME=str(co.parent / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")
    (co / ".gittem").mkdir(exist_ok=True)
    for f, text in OLD_SETTINGS.items():
        (co / ".gittem" / f).write_text(text)

    def found():
        out = json.loads(sh([gm, "check", "--all", "--json", "--repo", str(co)], env=env, check=False))
        return out["parse_errors"], {c["id"]: (c["status"], c["violation_count"]) for c in out["checks"] if c["id"].startswith("gm-")}

    (e0, before) = found()
    t = time.time()
    sh([gm, "config", "--repo", str(co), "migrate"], env=env)
    ms = round((time.time() - t) * 1000)
    (e1, after) = found()
    text = (co / "gittem.toml").read_text()
    view = json.loads(sh([gm, "config", "--repo", str(co), "--json"], env=env, check=False))
    comments = all(c in text for c in ("# Ours.", "# besides main", "# What is left to do."))
    ok = len(before) == 2 and before == after and not e0 and not e1 and comments and not view["old"] and not view["problems"]
    shutil.rmtree(co, ignore_errors=True)
    return {"repo": name, "checks": after, "same": before == after, "comments": comments, "ms": ms, "problems": view["problems"] + e1, "pass": ok}


def check_generate(gm, work, name, r):
    """`contents` is declared first and reads what `names` writes from the repository's README."""
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name / "generate"
    run.mkdir(parents=True, exist_ok=True)
    main = run / "main"
    sh(["git", "clone", "-q", "--shared", str(src), str(main)])
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")

    def go(*args):
        t = time.time()
        p = subprocess.run([gm, *args, "--json"], cwd=main, env=env, capture_output=True, text=True)
        return json.loads(p.stdout), p.returncode, (time.time() - t) * 1000

    states = lambda v: {g["name"]: g["status"] for g in v["generators"]}
    recognized, _, ms = go("generate", "--list")
    (main / "gm-bench").mkdir()
    (main / "gittem.toml").write_text(GENERATORS)
    # An agent may be running this: it gets the default branch's file, so that is where it goes.
    git(main, "checkout", "-q", "-B", r["branch"])
    for cmd in re.findall(r'run = "(.*)"', GENERATORS)[::-1]:
        sh(["sh", "-c", cmd], cwd=main)
    git(main, "add", "-f", "gittem.toml", "gm-bench")
    git(main, "-c", "user.name=gm bench", "-c", "user.email=bench@example.invalid", "commit", "-q", "-m", "bench: generators")
    git(main, "update-ref", f"refs/remotes/origin/{r['branch']}", "HEAD")
    git(main, "checkout", "-q", "-b", "gm-work")
    steps = {}
    readme = sorted(p for p in main.glob("README*") if p.is_file())[0]
    other = next(main / f for f in git(main, "ls-files").splitlines() if not f.startswith(("README", "gm-bench", ".gittem")) and (main / f).is_file())
    with open(other, "a") as f:
        f.write("\n")
    steps["nothing for an unrelated edit"] = states(go("generate", "--list")[0]) == {"names": "current", "contents": "current"}
    with open(readme, "a") as f:
        f.write("\ngm bench\n")
    before = git(main, "status", "--porcelain")
    v, code, check_ms = go("generate", "--check")
    steps["stale named"] = code == 1 and states(v) == {"names": "stale", "contents": "stale"}
    steps["tree put back"] = git(main, "status", "--porcelain") == before
    v, code, _ = go("generate")
    steps["in order"] = code == 0 and [g["name"] for g in v["generators"]] == ["names", "contents"] and states(v) == {"names": "generated", "contents": "generated"}
    steps["then current"] = go("generate", "--check")[1] == 0
    git(main, "checkout", "-q", "--", str(readme.relative_to(main)), "gm-bench")
    with open(main / "gm-bench/contents.md", "a") as f:
        f.write("by hand\n")
    hits = [v["path"] for c in go("check")[0]["checks"] if c["id"] == "generated-files" for v in c["violations"]]
    steps["hand edit named"] = hits == ["gm-bench/contents.md"]
    return {"repo": name, "recognized": [g["name"] for g in recognized["generators"]], "list_ms": ms, "check_ms": check_ms,
            "failed": [k for k, ok in steps.items() if not ok], "pass": all(steps.values())}


def check_contracts(gm, work, name, r):
    """The commits of the default branch that touch a contract file, each compared with its parent.
    contracts.json has the ones read by hand: true for a break, which gm must find; false for one
    that isn't, which it may not name; a text for a false alarm it still gives, and why."""
    src = work / "history" / name
    if not src.exists():
        src.parent.mkdir(parents=True, exist_ok=True)
        sh(["git", "clone", "-q", "--no-checkout", "--single-branch", f"--shallow-since={r['since']}", r["url"], str(src)])
    # The oldest commit of a shallow clone has no parent to compare with.
    shas = [l.split() for l in git(src, "log", "--first-parent", "--format=%H %P", r["commit"], "--", *r["contracts"]).splitlines()]
    env = dict(os.environ, GITTEM_HOME=str(work / "run" / STAMP / name / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")

    def ask(sha):
        t = time.time()
        d = json.loads(sh([gm, "changelog", "diff", "--rev", sha, "--json", "--repo", str(src)], env=env))
        found = [f"{i['path']}: {i['before']}" for i in d["items"] if i["kind"] == "contract"]
        return sha, found, (time.time() - t) * 1000

    with concurrent.futures.ThreadPoolExecutor(3) as ex:
        asked = list(ex.map(ask, [s[0] for s in shas if len(s) > 1]))
    flagged = {sha[:10]: found for sha, found, _ in asked if found}
    judged = json.loads((HERE / "contracts.json").read_text()).get(name, {})
    wrong = sorted(s for s, right in judged.items() if right is False and s in flagged)
    known = sorted(s for s, right in judged.items() if isinstance(right, str) and s in flagged)
    missed = sorted(s for s, right in judged.items() if right is True and s not in flagged)
    return {"repo": name, "commits": len(asked), "flagged": flagged, "judged": len([s for s in flagged if s in judged]), "wrong": wrong, "known_false": known, "missed": missed,
            "ms": statistics.median(ms for _, _, ms in asked) if asked else 0, "pass": bool(asked) and not wrong and not missed}


def made_up(n, letters, seed=7):
    """Text a random generator could have made, the same on each run, so no real-looking key is in this file."""
    rng = random.Random(seed)
    return "".join(rng.choice(letters) for _ in range(n))


def check_credentials(gm, work, name, r):
    """The whole repository as if one change had added it: credentials.json has what was read by hand,
    true for a credential and a text for a false alarm, and why. Then credentials and look-alikes
    planted in a small change: gm must find the first and none of the second."""
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name / "credentials"
    run.mkdir(parents=True, exist_ok=True)
    co = run / "co"
    sh(["git", "clone", "-q", "--shared", str(src), str(co)])
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off", RUST_LOG="warn")

    def ask(base):
        t = time.time()
        d = json.loads(sh([gm, "check", "--only", "credentials", "--base", base, "--json", "--repo", str(co)], env=env, check=False))
        found = [v for c in d["checks"] for v in c["violations"]]
        return d, found, (time.time() - t) * 1000

    tree = git(co, "hash-object", "-t", "tree", "/dev/null").strip()
    empty = git(co, "-c", "user.name=b", "-c", "user.email=b@example.com", "commit-tree", tree, "-m", "empty").strip()
    d, found, all_ms = ask(empty)
    judged = json.loads((HERE / "credentials.json").read_text()).get(name, {})
    at = lambda v: f"{v['path']}:{v['line']}"
    guess = lambda v: any(w in v["message"] for w in ("a random value", "a Google API key", "a signed token"))
    alnum = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
    a, hexa = (lambda n: made_up(n, alnum)), made_up(40, "0123456789abcdef")
    real = [f'gh = "ghp_{a(36)}"', f'aws = "AKIA{made_up(16, "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")}"', f'mail = "SG.{a(22)}.{a(43)}"',
            f'db = "postgres://shop:{a(18)}@db.bookshop.io/shop"', f'api_token = "{a(32)}"']
    fake = ['aws = "AKIAIOSFODNN7EXAMPLE"', f'gh = "ghp_{"x" * 36}"', f'integrity = "sha512-{a(80)}=="', f'commit = "{hexa}"',
            'token = "7c9e6679-7425-40de-944b-e07fc1f90ae7"', 'db = "postgres://shop:password@localhost/shop"', 'api_token = os.environ["API_TOKEN"]',
            f'public_key = "{a(32)}"']
    (co / "gm_bench_shop.py").write_text("\n".join(real + fake) + "\n")
    _, new, _ = ask("HEAD")
    ms = statistics.median(ask("HEAD")[2] for _ in range(3))
    lines = {v["line"] for v in new if v["path"] == "gm_bench_shop.py"}
    want = set(range(1, len(real) + 1))
    files = len(git(co, "ls-files").splitlines())
    shutil.rmtree(co, ignore_errors=True)
    unread = [f"{at(v)} {v['message']}" for v in found if at(v) not in judged]
    count = d["checks"][0]["violation_count"] if d["checks"] else 0
    return {"repo": name, "files": files, "count": count, "sure": sum(not guess(v) for v in found), "guessed": sum(guess(v) for v in found),
            "false": [at(v) for v in found if isinstance(judged.get(at(v)), str)], "unread": unread, "planted": len(lines & want), "of": len(want),
            "extra": sorted(lines - want), "all_ms": all_ms, "ms": ms, "pass": want == lines and not unread and count == len(found)}


SNAPSHOT_COMMANDS = ["git reset --hard", "git reset --hard HEAD~1", "git checkout -- .", "git restore --staged --worktree .", "git clean -fd", "rm -r {folder}",
                     "git stash -u && git stash drop", "git reset --hard && git clean -fd"]


def check_snapshots(gm, work, name, r, rng):
    """Staged, unstaged, new and deleted files in the repository, then each command that throws them
    away, as an agent would run it: the hook before it, the command, the hook after it, which must
    say what is gone, and `gm worktree back`. Every file's bytes and mode, the index and HEAD must be
    as they were, and again after undoing that."""
    src = pristine(work, name, r)
    run = work / "run" / STAMP / name / "snapshots"
    run.mkdir(parents=True, exist_ok=True)
    co = run / "co"
    sh(["git", "clone", "-q", "--shared", str(src), str(co)])
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", RUST_LOG="warn")
    who = ["-c", "user.name=b", "-c", "user.email=b@example.com"]
    git(co, *who, "commit", "-q", "--allow-empty", "--no-verify", "-m", "one more")
    tracked = [f for f in git(co, "ls-files", "-z").split("\0") if f and (co / f).is_file() and not (co / f).is_symlink()]
    pick = rng.sample(tracked, min(16, len(tracked)))
    staged, both, unstaged, gone = (pick[i::4] for i in range(4))
    add = lambda f, t: open(co / f, "ab").write(t.encode())
    for f in staged + both:
        add(f, "\nstaged\r\n")
    git(co, "add", "--", *staged, *both)
    for f in both + unstaged:
        add(f, "\nnot staged\n")
    for f in gone:
        (co / f).unlink()
    folder = next((f.split("/")[0] for f in both + unstaged + staged if "/" in f), "gm_bench_new")
    for i in range(5):
        p = co / ["gm_bench_new", folder][i % 2] / f"gm bench {i}.txt"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(f"new {i}\n")

    def look():
        """Every file of the checkout, but for those that didn't change since the last look."""
        out = {}
        for top, dirs, names in os.walk(co):
            dirs[:] = [d for d in dirs if d != ".git"]
            for n in names:
                p = os.path.join(top, n)
                st = os.lstat(p)
                key = (p, st.st_mtime_ns, st.st_ino, st.st_size, st.st_mode)
                if key not in seen:
                    seen[key] = os.readlink(p) if os.path.islink(p) else hashlib.sha1(Path(p).read_bytes()).hexdigest()
                out[p] = (seen[key], st.st_mode & 0o111)
        return out, git(co, "ls-files", "-s"), git(co, "status", "--porcelain", "-uall"), git(co, "rev-parse", "HEAD")

    def hook(event, cmd):
        v = {"hook_event_name": event, "tool_name": "Bash", "cwd": str(co), "session_id": "bench", "tool_input": {"command": cmd}, "tool_response": {"stdout": "", "stderr": ""}}
        t = time.time()
        p = subprocess.run([gm, "context", "hook"], input=json.dumps(v), capture_output=True, text=True, env=env, cwd=co)
        return p.stdout, (time.time() - t) * 1000

    seen, wrong, before_ms, after_ms = {}, [], [], []
    was = look()
    for cmd in SNAPSHOT_COMMANDS:
        cmd = cmd.format(folder=shlex.quote(folder))
        _, ms = hook("PreToolUse", cmd)
        before_ms.append(ms)
        if look() != was:
            wrong.append(f"{cmd}: the snapshot changed something")
        subprocess.run(["sh", "-c", cmd], cwd=co, capture_output=True, env=dict(env, GIT_AUTHOR_NAME="b", GIT_AUTHOR_EMAIL="b@example.com", GIT_COMMITTER_NAME="b", GIT_COMMITTER_EMAIL="b@example.com"))
        after = look()
        said, ms = hook("PostToolUse", cmd)
        after_ms.append(ms)
        m = re.search(r"gm worktree back ([0-9a-f]+)", said)
        if after == was or not m:
            wrong.append(f"{cmd}: {'it did nothing' if after == was else 'the agent was not told'}")
            break
        back = json.loads(sh([gm, "worktree", "back", m[1], "--json"], env=env, cwd=co))
        if look() != was:
            wrong.append(f"{cmd}: not as it was")
        undone = json.loads(sh([gm, "worktree", "back", back["undo"], "--json"], env=env, cwd=co))
        if look() != after:
            wrong.append(f"{cmd}: undoing the way back")
        sh([gm, "worktree", "back", undone["undo"], "--json"], env=env, cwd=co)
    plain = statistics.median(hook("PreToolUse", "git status")[1] for _ in range(5))
    shutil.rmtree(co, ignore_errors=True)
    return {"repo": name, "files": len(tracked), "commands": len(SNAPSHOT_COMMANDS), "wrong": wrong, "before_ms": statistics.median(before_ms), "before_max": max(before_ms),
            "after_ms": statistics.median(after_ms), "plain_ms": plain, "pass": not wrong}


def check_similar(gm, work, name, r, port, rng):
    """Issues of the last 120 days that people closed as duplicates, each asked of a hub as if it
    were about to be filed: is the original among the first three, and is it named unasked? And as
    many issues nobody marked, to count how often it speaks on those. Reads GitHub with `gh`."""
    owner = r["url"].removeprefix("https://github.com/").removesuffix(".git")
    since = time.strftime("%Y-%m-%d", time.gmtime(time.time() - 120 * 86400))
    fields = "... on Issue { number title body stateReason duplicateOf { number repository { nameWithOwner } } }"

    def search(more):
        q = f"query($q: String!) {{ search(type: ISSUE, first: 100, query: $q) {{ nodes {{ {fields} }} }} }}"
        return json.loads(sh(["gh", "api", "graphql", "-f", "query=" + q, "-f", f"q=repo:{owner} is:issue created:>{since} sort:created-desc {more}"]))["data"]["search"]["nodes"]

    here = lambda i: (i.get("duplicateOf") or {}).get("repository", {}).get("nameWithOwner", "").lower() == owner.lower()
    dups = [i for i in search("reason:duplicate") if here(i)][:40]
    if len(dups) < 3:
        return None
    originals = {i["duplicateOf"]["number"] for i in dups}
    others = [i for i in search("") if i["stateReason"] != "DUPLICATE" and not i["duplicateOf"] and i["number"] not in originals]
    others = rng.sample(others, min(len(others), 40))
    run = work / "run" / STAMP / name / "similar"
    co = run / "co"
    co.mkdir(parents=True, exist_ok=True)
    git(co, "init", "-q", "-b", "main")
    git(co, "remote", "add", "origin", r["url"])
    git(co, "-c", "user.name=b", "-c", "user.email=b@example.com", "commit", "-q", "--allow-empty", "-m", "bench")
    hub = Hub(gm, port, co, run / "home", f"similar-{name}").start()
    try:
        ask = lambda i: hub.post("/api/similar", {"title": i["title"], "body": i["body"], "number": i["number"], "before": i["number"], "limit": 3, "wait": 300})
        there = lambda n: hub.post("/api/similar", {"title": f"#{n}", "limit": 1, "wait": 300})["title"] is not None
        t = time.time()
        read = ask(dups[0])["read"]
        read_s = time.time() - t
        if read["error"] or not read["at"]:
            raise RuntimeError(f"not read: {read}")
        first = three = named = spoke = known = 0
        ms, missed = [], []
        for i in dups:
            t = time.time()
            near = ask(i)["similar"]
            ms.append((time.time() - t) * 1000)
            want = i["duplicateOf"]["number"]
            at = next((n for n, h in enumerate(near) if want in (h["number"], h.get("duplicate_of"))), None)
            known += there(want)
            first += at == 0
            three += at is not None
            named += at == 0 and near[0]["strong"]
            if at is None:
                missed.append([i["number"], want])
        said = []
        for i in others:
            near = ask(i)["similar"]
            if near and near[0]["strong"]:
                spoke += 1
                said.append([i["number"], near[0]["number"]])
    finally:
        hub.stop()
    return {"repo": name, "issues": read["issues"], "pulls": read["pull_requests"], "read_s": read_s, "duplicates": len(dups), "known": known, "first": first, "three": three, "named": named,
            "missed": missed, "others": len(others), "spoke": spoke, "said": said, "ms": statistics.median(ms), "pass": spoke * 10 <= max(len(others), 10)}


def check_ci(gm, work, name, r):
    """`gm ci check` on the repository's own workflows, then on a copy with one gap of each kind
    planted. Every finding on the pinned commit was read by hand: CI_FALSE has the ones that are wrong."""
    src = pristine(work, name, r)
    if not list((src / ".github/workflows").glob("*.y*ml")):
        return None
    run = work / "run" / STAMP / name / "ci"
    run.mkdir(parents=True, exist_ok=True)
    co = run / "co"
    sh(["git", "clone", "-q", "--shared", str(src), str(co)])
    env = dict(os.environ, GITTEM_HOME=str(run / "home"), GITTEM_HUB="http://127.0.0.1:9", RUST_LOG="warn")

    def ask():
        t = time.time()
        d = json.loads(sh([gm, "ci", "check", "--json", "--repo", str(co)], env=env, check=False))
        return d, (time.time() - t) * 1000

    d, ms = ask()
    key = lambda f: (f["rule"], f["file"], f["about"])
    own = {key(f) for f in d["findings"]}
    (co / ".github/workflows/gm-planted.yml").write_text(CI_PLANTED)
    git(co, "add", "-A")
    new = {key(f) for f in ask()[0]["findings"]} - own
    w = ".github/workflows/gm-planted.yml"
    want = {("dead-filter", w, "gm-nowhere/**"), ("injection", w, "github.head_ref"), ("never-runs", w, "gm-down"), ("weak-gate", w, "gm-green")}
    shutil.rmtree(co, ignore_errors=True)
    false = [k for k in own if (name, *k) in CI_FALSE]
    return {"repo": name, "workflows": d["workflows"], "files": d["files"], "checked": d["checked"], "findings": sorted(own), "false": false,
            "not_checked": d["not_checked"], "planted": len(new & want), "of": len(want), "extra": sorted(new - want), "ms": ms, "pass": new == want}


def check_env_import(gm, work, name, r, scripts_max=60):
    """`gm secrets import` on the example env files, which must give every variable set in them, and
    on the repository's own scripts. None of those reads a secret manager's API unless it says so, so
    a proposal from any other script is a false one. Only reads."""
    src = pristine(work, name, r)
    tracked = [f for f in git(src, "ls-files").split("\n") if f and (src / f).is_file() and not (src / f).is_symlink()]
    env = dict(os.environ, GITTEM_HOME=str(work / "run" / STAMP / name / "env-import"), GITTEM_HUB="http://127.0.0.1:9", RUST_LOG="warn")
    took = []

    def ask(f):
        t = time.time()
        o = subprocess.run([gm, "secrets", "import", str(src / f)], cwd=src, env=env, capture_output=True, text=True, timeout=60)
        took.append((time.time() - t) * 1000)
        return o

    examples, missed, false, crashed = 0, [], [], []
    for f in [f for f in tracked if re.search(r"(^|/)\.?env[.\w-]*\.(example|sample|template|dist)$", f)]:
        names = set(re.findall(r"^(?:export )?([A-Z][A-Z0-9_]*)=", (src / f).read_text(errors="replace"), re.M))
        if not names:
            continue
        examples += 1
        o = ask(f)
        said = o.stdout + o.stderr
        crashed += [f] if "panicked" in said else []
        missed += [f"{f}: {n}" for n in sorted(names) if not re.search(rf"\b{n}\b", said)]
    scripts = [f for f in tracked if re.search(r"\.(sh|bash|py|js|mjs|cjs|ts)$", f) and (src / f).stat().st_size < 200_000]
    # Scripts by name and folder first: they are what someone would pass.
    scripts.sort(key=lambda f: (not re.search(r"(^|/)(scripts?|bin|tools?|ci|deploy|\.github)/|\.sh$", f), f))
    for f in scripts[:scripts_max]:
        o = ask(f)
        if "panicked" in o.stdout + o.stderr:
            crashed.append(f)
        elif o.returncode == 0 and not re.search(r"secrets?-?manager", (src / f).read_text(errors="replace"), re.I):
            false.append(f)
    return {"repo": name, "examples": examples, "scripts": len(scripts[:scripts_max]), "missed": missed, "false": false, "crashed": crashed,
            "ms": statistics.median(took) if took else 0, "pass": not missed and not false and not crashed}


# Findings on the pinned commits that turned out wrong when read, as (repo, rule, file, about).
CI_FALSE = set()
CI_PLANTED = """on:
  pull_request:
    types: [opened, synchronize, closed]
    paths: ['**', 'gm-nowhere/**']
jobs:
  gm-build:
    if: github.event.action != 'closed'
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: echo "${{ github.head_ref }}" && make
  gm-test:
    needs: gm-build
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: make test
  gm-down:
    needs: gm-build
    if: github.event.action == 'closed'
    runs-on: ubuntu-latest
    steps:
      - run: ./down.sh
  gm-green:
    needs: gm-test
    if: always()
    runs-on: ubuntu-latest
    steps:
      - run: exit ${{ contains(needs.*.result, 'failure') && 1 || 0 }}
"""


def forge_checkout(work, name, r):
    d = work / "forge" / name
    if not (d / ".git").exists():
        d.mkdir(parents=True, exist_ok=True)
        git(d, "init", "-q")
        git(d, "remote", "add", "origin", r["url"])
        log(name, "fetching the tip of", r["branch"])
        git(d, "fetch", "-q", "--depth", "1", "origin", r["branch"])
        git(d, "update-ref", f"refs/remotes/origin/{r['branch']}", "FETCH_HEAD")
        git(d, "symbolic-ref", "refs/remotes/origin/HEAD", f"refs/remotes/origin/{r['branch']}")
        git(d, "checkout", "-q", "-b", "gm-change", "FETCH_HEAD")
        git(d, "-c", "user.name=gm bench", "-c", "user.email=bench@example.invalid", "commit", "-q", "--allow-empty", "-m", "bench: a change")
    return d


def gh_json(args):
    try:
        return json.loads(sh(["gh", *args], timeout=60))
    except (RuntimeError, ValueError, subprocess.TimeoutExpired) as e:
        return {"error": str(e)[:200]}


def check_forge(gm, work, name, r, port, features):
    d = forge_checkout(work, name, r)
    home = work / "run" / STAMP / name / "forge-home"
    res = {"repo": name, "tip": git(d, "rev-parse", "--short", "origin/" + r["branch"]).strip()}
    hub = Hub(gm, port, d, home, name + "-forge", fetch=True).start()
    try:
        if "ready" in features:
            t0, view = time.time(), {}
            while time.time() - t0 < 120:
                view = hub.get("/api/forge", project=hub.project) or {}
                if view.get("open_pulls") or view.get("error"):
                    break
                time.sleep(2)
            pulls = view.get("open_pulls") or []
            res["forge_error"] = view.get("error")
            res["open_pulls_seen"] = len(pulls)
            chosen = []
            drafts = [p for p in pulls if p.get("state") == "draft"]
            ready_like = [p for p in pulls if p.get("state") != "draft"]
            chosen += ready_like[:2] + drafts[:1]
            rows = []
            owner_repo = r["url"].split("github.com/")[1]
            for p in chosen:
                n = p["number"]
                try:
                    v = hub.get("/api/ready", project=hub.project, pr=n)
                except urllib.error.HTTPError as e:
                    rows.append({"pr": n, "error": e.read().decode()[:300]})
                    continue
                g = gh_json(["pr", "view", str(n), "-R", owner_repo, "--json", "isDraft,mergeStateStatus,reviewDecision,mergeable"])
                rows.append({"pr": n, "title": v.get("title"), "detail": (v.get("detail") or "")[:600],
                             "state": (v.get("verdict") or {}).get("state"), "github": g})
            res["ready"] = rows
        if "failures" in features:
            env = dict(hub.env)
            out = sh([gm, "failures", "tests/gm_bench/test_never_existed.py::test_nothing", "--repo", str(d), "--json"],
                     cwd=d, env=env, check=False, timeout=300)
            try:
                v = json.loads(out)
            except ValueError:
                v = {"raw": out[-800:]}
            res["failures_synthetic"] = v
            # The base branch's CI as the command read it (kept under GITTEM_HOME for the hub).
            real, ci = [], {}
            for f in sorted((home / "cache" / "base-ci").glob("*.json"), key=lambda f: f.stat().st_mtime):
                ci = json.loads(f.read_text())
            res["base_ci"] = {k: [{kk: r.get(kk) for kk in ("workflow", "conclusion", "sha", "date", "url")} | {"tests": len(r.get("tests") or [])}
                                  for r in ci.get(k) or []] for k in ("tip", "at_commit")} | {"error": ci.get("error")}
            for run in (ci.get("at_commit") or []) + (ci.get("tip") or []):
                if run.get("conclusion") == "failure":
                    real += [t for t in run.get("tests") or [] if t not in real]
            if real:
                out = sh([gm, "failures", *real[:3], "--repo", str(d), "--json"], cwd=d, env=env, check=False, timeout=300)
                try:
                    res["failures_base_red"] = json.loads(out)
                except ValueError:
                    res["failures_base_red"] = {"raw": out[-800:]}
    finally:
        hub.stop()
    return res


# ---------------------------------------------------------------------------------------------


def md_summary(results):
    L = [f"Run {results['stamp']} with `{results['gm_version']}`.", ""]
    b = [x for x in results["breaks"] if x]
    if b:
        L += ["### Breaks (AS13)", "", "| repo | indexed files (languages sampled) | removals detected (sampled symbols) | flagged (use in a tracked file) | after | use in a new untracked file | elsewhere: worktree / base | after-edit names it | keep-edit silent | common name left out |",
              "|---|---|---|---|---|---|---|---|---|---|"]
        for x in b:
            e = x.get("e2e") or {}
            n = x.get("sampled_symbols", 0)
            det = sum(r["detected"] for r in x.get("recognition", []))
            rate = f"{det}/{n} ({det / n:.0%})" if n else "0 (not indexed)"
            mix = {}
            for r in x.get("recognition", []):
                mix[r["lang"]] = mix.get(r["lang"], 0) + r["symbols"]
            langs = ", ".join(f"{l} {c / n:.0%}" for l, c in sorted(mix.items(), key=lambda kv: -kv[1])[:3]) if n else "none"
            if "skipped" in e:
                L.append(f"| {x['repo']} | {x.get('indexed_files')} ({langs}) | {rate} | skipped: {e['skipped']} | | | | | | |")
                continue
            yn = lambda v: "n/a" if v is None else ("yes" if v else "**no**")
            L.append(f"| {x['repo']} | {x.get('indexed_files')} ({langs}) | {rate} | {yn(e.get('flagged'))} | {e.get('seconds')} s | {yn(e.get('untracked_flagged'))} | "
                     f"{yn(e.get('elsewhere_worktree'))} / {yn(e.get('elsewhere_base'))} | {yn(e.get('edited_names_it'))} | "
                     f"{yn(e.get('keep_edit_silent'))} | {yn(e.get('common_not_flagged'))} |")
        L.append("")
    f = [x for x in results["effects"] if x]
    if f:
        L += ["### Effects (AS20)", "", "| repo | commands | flagged | kinds | looks lasting, not flagged | looks local, flagged |", "|---|---|---|---|---|---|"]
        for x in f:
            L.append(f"| {x['repo']} | {x['commands']} | {x['flagged_commands']} | {', '.join(f'{k} {v}' for k, v in sorted(x['kinds'].items()))} | "
                     f"{len(x['possible_misses'])} | {len(x['possible_false_alarms'])} |")
        L.append("")
    rs = [x for x in results.get("resources", []) if x]
    if rs:
        L += ["### Resources on demand (C12)", "",
              "| repo | commands | need the engine | started for the first | hook with a need (p50 / max) | hook without (p50 / max) | looks like a need, missed | a need, doesn't look like one |",
              "|---|---|---|---|---|---|---|---|"]
        for x in rs:
            hm = lambda h: f"{h['p50']} / {h['max']} ms" if h else "-"
            st = "-" if x["started"] is None else ("yes" if x["started"] else "**no**")
            L.append(f"| {x['repo']} | {x['commands']} | {x['needing']} | {st} | {hm(x['hook_ms_need'])} | {hm(x['hook_ms_none'])} | "
                     f"{len(x['possible_misses'])} | {len(x['possible_false_alarms'])} |")
        L.append("")
    t = [x for x in results["latency"] if x]
    if t:
        L += ["### Latency", "", "| repo | files | symbols | index | hub ready | RSS | session start | edited, first (p50 / max) | edited, again (p50 / max) | stop | first conflict pass |",
              "|---|---|---|---|---|---|---|---|---|---|---|"]
        for x in t:
            i = x.get("index") or {}
            L.append(f"| {x['repo']} | {i.get('files')} | {i.get('symbols')} | {i.get('ms')} ms | {x['ready_s']} s | {x.get('rss_mb_after')} MB | "
                     f"{x['session_start_ms']} ms | {x['edited_first_ms']['p50']} / {x['edited_first_ms']['max']} ms | "
                     f"{x['edited_again_ms']['p50']} / {x['edited_again_ms']['max']} ms | {x['stop_ms']} ms | {x['conflicts_first_s']} s |")
        L.append("")
    dp = [x for x in results.get("deploys", []) if x]
    if dp:
        L += ["### What a change deploys (I9)", "", "| repo | deployables | edited | listed as changed | other ones changed | reached by calls / by the build | time | pass |",
              "|---|---|---|---|---|---|---|---|"]
        for x in dp:
            for i, w in enumerate(x["rows"] or [None]):
                head = f"| {x['repo']} | {x['units']} | " if i == 0 else "| | | "
                if w is None:
                    L.append(head + "no deployable with code of its own | - | - | - | - | " + ("yes" if x["pass"] else "**no**") + " |")
                    continue
                L.append(head + f"{w['unit']} ({w['kind']}): `{w['file']}` | {'yes' if w['listed'] else '**no**'} | "
                         f"{', '.join(w['others_changed']) or 'none'} | {w['uses']} / {w['includes']} | {w['secs']} s | "
                         + (("yes" if x["pass"] else "**no**") if i == 0 else "") + " |")
        L.append("")
    rt = [x for x in results.get("routes", []) if x]
    if rt:
        L += ["### Routes", "", "| repo | routes (by language) | files with most | known route found | from a test or example | contracts pass |",
              "|---|---|---|---|---|---|"]
        for x in rt:
            langs = ", ".join(f"{k} {v}" for k, v in sorted(x["by_lang"].items(), key=lambda kv: -kv[1])) or "-"
            top = "; ".join(f"`{f}` {n}" for f, n in x["files"][:2]) or "-"
            known = "-" if x["known"] is None else (f"`{x['known']}`: " + ("yes" if x["known_found"] else "**no**"))
            L.append(f"| {x['repo']} | {x['routes']} ({langs}) | {top} | {known} | {len(x['misplaced']) or 'none'} | {x['build_ms']} ms |")
        L.append("")
    oc = [x for x in results.get("own_checks", []) if x]
    if oc:
        L += ["### Own checks (R11)", "", "| repo | found | drafts parse | run by `gm verify` | pre-commit hooks | plan, before / after pasting | pass |",
              "|---|---|---|---|---|---|---|"]
        for x in oc:
            found = ", ".join(f"`{f}`" for f in x["found"]) or "none"
            in_ci = len(x["found"]) - x["run"] - len(x["not_run"])
            run = f"{x['run']} of {len(x['found'])}" + (f", {in_ci} already a CI step" if in_ci else "") + (
                f" (not: {', '.join(x['not_run'])})" if x["not_run"] else "")
            hooks = x["pre_commit"] or "-"
            if x["hooks_twice"]:
                hooks += ", **twice**"
            L.append(f"| {x['repo']} | {found} | {x['parsed']} of {len(x['found'])}"
                     f"{'' if not x['parse_errors'] else ' (**' + str(x['parse_errors']) + ' errors**)'} | {run} | {hooks} | "
                     f"{x['plan_ms'][0]} / {x['plan_ms'][1]} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    bc = [x for x in results.get("build_caches", []) if x]
    if bc:
        L += ["### Build caches", "", "| repo | caches found | missed | not there | time | pass |", "|---|---|---|---|---|---|"]
        for x in bc:
            found = ", ".join(f"{t} ({s})" for t, s in x["tools"].items()) or "none"
            L.append(f"| {x['repo']} | {found} | {', '.join(x['missing'])} | {', '.join(x['extra'])} | {x['ms']} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    st = [x for x in results.get("setup", []) if x]
    if st:
        L += ["### Setup that has stopped working", "", "| repo | planted faults reported | healthy twins reported | its own setup | wrong | pass |", "|---|---|---|---|---|---|"]
        for x in st:
            own = "; ".join(x["own"][:3]) + (f" and {len(x['own']) - 3} more" if len(x["own"]) > 3 else "") or "nothing"
            L.append(f"| {x['repo']} | {x['reported']} of {x['planted']} | {len(x['extra']) or 'none'} | {own} | {len(x['wrong']) or 'none'} | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    ru = [x for x in results.get("rules", []) if x]
    if ru:
        L += ["### Rules switched on in old code", "", "| repo | violations recorded / scanned | files | steps right | whole tree | pass |", "|---|---|---|---|---|---|"]
        for x in ru:
            bad = [k for k, ok in x["steps"].items() if not ok]
            L.append(f"| {x['repo']} | {x['violations']} / {x['scan']} | {x['files']} | {len(x['steps']) - len(bad)} of {len(x['steps'])}"
                     f"{' (not: ' + ', '.join(bad) + ')' if bad else ''} | {x['ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    co = [x for x in results.get("code", []) if x]
    if co:
        L += ["### Rules about the shape of code", "", "| repo | rules | findings | ast-grep's | differ | whole tree without | with | ast-grep scan | pass |", "|---|---|---|---|---|---|---|---|---|"]
        for x in co:
            has = x["scan"] is not None
            L.append(f"| {x['repo']} | {x['rules']} | {x['findings']} | {x['scan'] if has else 'not run'} | {len(x['differ']) or 'none' if has else '-'} | {x['ms_without']:.0f} ms | {x['ms']:.0f} ms | "
                     f"{format(x['scan_ms'], '.0f') + ' ms' if has else '-'} | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    ic = [x for x in results.get("incidents", []) if x]
    if ic:
        L += ["### Lessons from incidents", "", "| repo | write-ups on the right code | wrong | shown on opening the file | time | pass |", "|---|---|---|---|---|---|"]
        for x in ic:
            L.append(f"| {x['repo']} | {x['right']} of {x['of']} | {'; '.join(x['wrong']) or 'none'} | {x['shown']} of {x['opened']} | {x['ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    nt = [x for x in results.get("notes", []) if x]
    if nt:
        L += ["### Notes on patterns, packages, variables and tables", "", "| repo | notes on | told where it applies | silent elsewhere | wrong | time to add, median | pass |", "|---|---|---|---|---|---|---|"]
        for x in nt:
            L.append(f"| {x['repo']} | {', '.join(f'`{a}`' for a in x['anchors']) or '-'} | {x['told']} of {x['asked']} | {x['silent']} of {x['quiet']} | {'; '.join(x['wrong']) or 'none'} | {x['ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    dr = [x for x in results.get("dropped", []) if x]
    if dr:
        L += ["### Changes a merge would drop", "", "| repo | merged branches | asked about | files | wrong | missed | gm base p50 | pass |", "|---|---|---|---|---|---|---|---|"]
        for x in dr:
            L.append(f"| {x['repo']} | {x['branches']} | {x['flagged']} | {len(x['files'])} | {len(x['wrong']) or 'none'} | {len(x['missed']) or 'none'} | {x['ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    mg = [x for x in results.get("migrations", []) if x]
    if mg:
        L += ["### Parallel migrations", "", "| repo | migrations (folders) | said of its own history | wrong | planted pair | told to both | gm base | pass |", "|---|---|---|---|---|---|---|---|"]
        for x in mg:
            L.append(f"| {x['repo']} | {x['migrations']} ({x['folders']}) | {len(x['said'])} | {len(x['wrong']) or 'none'} | {'none planted, ' if not x['planted'] else ''}{len(x['found'])} found | {x['told']} | {x['ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    gg = [x for x in results.get("generate", []) if x]
    if gg:
        L += ["### Generated code", "", "| repo | recognized | gm generate --list | --check, two stale | went wrong | pass |", "|---|---|---|---|---|---|"]
        for x in gg:
            L.append(f"| {x['repo']} | {', '.join(x['recognized']) or 'none'} | {x['list_ms']:.0f} ms | {x['check_ms']:.0f} ms | {', '.join(x['failed']) or 'nothing'} | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    ct = [x for x in results.get("contracts", []) if x]
    if ct:
        L += ["### Breaking changes to contracts", "", "| repo | commits that touch a contract | called breaking | of them read by hand | false alarms | missed | a commit | pass |", "|---|---|---|---|---|---|---|---|"]
        for x in ct:
            L.append(f"| {x['repo']} | {x['commits']} | {len(x['flagged'])} | {x['judged']} | {len(x['wrong']) + len(x['known_false']) or 'none'} | {len(x['missed']) or 'none'} | {x['ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    cr = [x for x in results.get("credentials", []) if x]
    if cr:
        L += ["### Credentials in a change", "", "| repo | files, all as if new | fails on | only warns on | false alarms | not read by hand | planted found | look-alikes flagged | whole repository | a small change | pass |", "|---|---|---|---|---|---|---|---|---|---|---|"]
        for x in cr:
            L.append(f"| {x['repo']} | {x['files']} | {x['sure']} | {x['guessed']} | {len(x['false']) or 'none'} | {len(x['unread']) or 'none'} | {x['planted']} of {x['of']} | {len(x['extra']) or 'none'} | {x['all_ms'] / 1000:.1f} s | {x['ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    sn = [x for x in results.get("snapshots", []) if x]
    if sn:
        L += ["### Snapshots before a command that throws work away", "", "| repo | files | commands undone | hook before, median | slowest | hook after | any other command | pass |", "|---|---|---|---|---|---|---|---|"]
        for x in sn:
            L.append(f"| {x['repo']} | {x['files']} | {x['commands'] if x['pass'] else '; '.join(x['wrong'])} | {x['before_ms']:.0f} ms | {x['before_max']:.0f} ms | {x['after_ms']:.0f} ms | {x['plain_ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    si = [x for x in results.get("similar", []) if x]
    if si:
        L += ["### Issues that are there already", "", "| repo | read: issues | pull requests | first read | recent duplicates | original was read | original first | in the first three | named unasked | other issues | spoke on | an answer | pass |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
        total = {k: sum(x[k] for x in si) for k in ("issues", "pulls", "duplicates", "known", "first", "three", "named", "others", "spoke")}
        rows = si + [dict(total, repo="**all**", read_s=statistics.median(x["read_s"] for x in si), ms=statistics.median(x["ms"] for x in si))]
        for x in rows:
            L.append(f"| {x['repo']} | {x['issues']} | {x['pulls']} | {x['read_s']:.0f} s | {x['duplicates']} | {x['known']} | {x['first']} | {x['three']} | {x['named']} | {x['others']} | {x['spoke']} | {x['ms']:.0f} ms | {'' if 'pass' not in x else 'yes' if x['pass'] else '**no**'} |")
        L.append("")
    cc = [x for x in results.get("ci", []) if x]
    if cc:
        L += ["### Gaps in CI", "", "| repo | workflows | files a job checks | findings | false | planted found | extra | time | pass |", "|---|---|---|---|---|---|---|---|---|"]
        for x in cc:
            L.append(f"| {x['repo']} | {x['workflows']} | {x['checked']} of {x['files']} | {len(x['findings'])} | {len(x['false']) or 'none'} | {x['planted']} of {x['of']} | {len(x['extra']) or 'none'} | {x['ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    ei = [x for x in results.get("env_import", []) if x]
    if ei:
        L += ["### Secrets policy from scripts and examples", "", "| repo | example env files | variables missed | scripts | false proposals | crashes | time | pass |", "|---|---|---|---|---|---|---|---|"]
        for x in ei:
            L.append(f"| {x['repo']} | {x['examples']} | {len(x['missed']) or 'none'} | {x['scripts']} | {len(x['false']) or 'none'} | {len(x['crashed']) or 'none'} | {x['ms']:.0f} ms | {'yes' if x['pass'] else '**no**'} |")
        L.append("")
    rf = [x for x in results.get("references", []) if x]
    if rf:
        L += ["### References", "", "| repo | find_references p50 | string uses listed / scanned | outside code listed / scanned | answers with qualified callers | wrong argument refused | check_changes without config | long-line files / minified now |",
              "|---|---|---|---|---|---|---|---|"]
        for x in rf:
            listed = sum(c["strings"] for c in x["calls"])
            scanned = sum(c["strings_scan"] for c in x["calls"])
            out_l = sum(c.get("outside", 0) for c in x["calls"])
            out_s = sum(c.get("outside_scan", 0) for c in x["calls"])
            nested = sum(1 for c in x["calls"] if c["nested_callers"])
            cc = x["check_changes"]
            L.append(f"| {x['repo']} | {x['p50_s']} s | {listed} / {scanned} | {out_l} / {out_s} | {nested} of {len(x['calls'])} | "
                     f"{'yes' if x['wrong_argument_refused'] else '**no**'} | ok: {cc['ok']}; {', '.join(cc['repository_checks']) or 'none found'} | "
                     f"{x['long_line_files']} / {x['minified_now']} |")
        L.append("")
    g = [x for x in results["forge"] if x]
    if g:
        L += ["### Ready (AS16) and failures (AS12)", "", "| repo | tip | PR | gittem says | GitHub merge state / review |", "|---|---|---|---|---|"]
        for x in g:
            for p in x.get("ready") or []:
                gh = p.get("github") or {}
                L.append(f"| {x['repo']} | {x['tip']} | #{p['pr']} | {(p.get('title') or p.get('error') or '')[:90]} | "
                         f"{gh.get('mergeStateStatus')} / {gh.get('reviewDecision') or '-'}{' (draft)' if gh.get('isDraft') else ''} |")
        L += ["", "| repo | base CI at the base commit | a test CI never failed | a test the base's CI failed |", "|---|---|---|---|"]
        for x in g:
            ci = (x.get("base_ci") or {}).get("at_commit") or []
            state = ", ".join(f"{r['workflow']} {r['conclusion']}" for r in ci[:4]) or "none read"
            lab = lambda v: "; ".join(f"`{f['label']}`" + (f" ({f['why'][:70]})" if f.get("why") else "") for f in (v or {}).get("failures", [])) or "-"
            L.append(f"| {x['repo']} | {state} | {lab(x.get('failures_synthetic'))} | {lab(x.get('failures_base_red'))} |")
        L.append("")
    return "\n".join(L)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--repo", action="append", help="only this repository (repeatable)")
    ap.add_argument("--feature", action="append", choices=FEATURES, help="only this check (repeatable)")
    ap.add_argument("--gm", default=str(ROOT / "target/release/gm"))
    ap.add_argument("--gm-commit", help="the gittem commit the binary was built from, when it's a copy outside this checkout")
    ap.add_argument("--work", default=os.environ.get("GM_FEATURES_DIR", str(Path(os.environ.get("TMPDIR", "/tmp")) / "gm-features")))
    ap.add_argument("--jobs", type=int, default=3, help="repositories at a time (one hub each)")
    ap.add_argument("--seed", type=int, default=7)
    ap.add_argument("--summarize", nargs="+", metavar="RESULTS_JSON", help="only rebuild results/latest.md from saved results")
    args = ap.parse_args()
    if args.summarize:
        # Later files win for the same check on the same repository.
        merged, by = {"errors": []}, {k: {} for k in ("breaks", "effects", "resources", "latency", "routes", "own_checks", "setup", "rules", "code", "incidents", "notes", "dropped", "ci", "env_import", "references", "deploys", "migrations", "generate", "build_caches", "contracts", "credentials", "snapshots", "similar", "forge")}
        for f in args.summarize:
            d = json.loads(Path(f).read_text())
            for k in by:
                for x in d.get(k, []):
                    by[k][x["repo"]] = x
            merged["errors"] += d.get("errors", [])
            merged["stamp"], merged["gm_version"] = d["stamp"], d["gm_version"]
        merged.update({k: list(v.values()) for k, v in by.items()})
        md = md_summary(merged)
        RESULTS.mkdir(exist_ok=True)
        (RESULTS / "latest.md").write_text(md + "\n")
        print(md)
        return
    global STAMP
    STAMP = datetime.datetime.now().strftime("%Y-%m-%d-%H%M%S")
    work = Path(args.work).resolve()
    (work / "src").mkdir(parents=True, exist_ok=True)
    repos = load_repos()
    names = args.repo or list(repos)
    wanted = args.feature or FEATURES
    gm = str(Path(args.gm).resolve())
    version = sh([gm, "--version"]).strip()
    results = {"stamp": STAMP, "gm_version": version, "gm_commit": args.gm_commit or gm_commit(gm), "breaks": [], "effects": [], "resources": [], "latency": [], "routes": [], "own_checks": [], "setup": [], "rules": [], "code": [], "incidents": [], "notes": [], "dropped": [], "ci": [], "env_import": [], "references": [],
               "deploys": [], "migrations": [], "generate": [], "build_caches": [], "contracts": [], "credentials": [], "snapshots": [], "similar": [], "config": [], "forge": [], "errors": []}

    ports = list(range(BASE_PORT, LAST_PORT + 1))
    free = list(ports)
    cv = threading.Condition()

    def with_port(fn):
        with cv:
            while not free:
                cv.wait()
            p = free.pop(0)
        try:
            return fn(p)
        finally:
            with cv:
                free.append(p)
                cv.notify()

    def one(name):
        r = repos[name]
        rng = random.Random(f"{args.seed}-{name}")
        # A repository with `only` is there for its history: the other checks leave it out.
        feats = [f for f in wanted if f in r.get("only", FEATURES)]
        if not feats:
            return
        try:
            if "only" not in r:
                pristine(work, name, r)
        except Exception as e:  # noqa: BLE001 - one repository's failure shouldn't stop the rest
            results["errors"].append({"repo": name, "step": "clone", "error": str(e)[:500]})
            return
        steps = []
        if "breaks" in feats and "breaks" in r["checks"]:
            steps.append(("breaks", lambda p: check_breaks(gm, work, name, r, p, rng)))
        if "effects" in feats and "effects" in r["checks"]:
            steps.append(("effects", lambda p: check_effects(gm, work, name, r, p)))
        if "resources" in feats:
            steps.append(("resources", lambda p: check_resources(gm, work, name, r, p)))
        if "latency" in feats and "latency" in r["checks"]:
            steps.append(("latency", lambda p: check_latency(gm, work, name, r, p, rng)))
        if "routes" in feats:
            steps.append(("routes", lambda p: check_routes(gm, work, name, r)))
        if "own-checks" in feats:
            steps.append(("own_checks", lambda p: check_own_checks(gm, work, name, r)))
        if "setup" in feats:
            steps.append(("setup", lambda p: check_setup(gm, work, name, r)))
        if "dropped" in feats and name in HISTORY:
            steps.append(("dropped", lambda p: check_dropped(gm, work, name, r)))
        if "ci" in feats:
            steps.append(("ci", lambda p: check_ci(gm, work, name, r)))
        if "env-import" in feats:
            steps.append(("env_import", lambda p: check_env_import(gm, work, name, r)))
        if "rules" in feats:
            steps.append(("rules", lambda p: check_rules(gm, work, name, r)))
        if "code" in feats:
            steps.append(("code", lambda p: check_code(gm, work, name, r)))
        if "incidents" in feats:
            steps.append(("incidents", lambda p: check_incidents(gm, work, name, r, p, rng)))
        if "notes" in feats:
            steps.append(("notes", lambda p: check_notes(gm, work, name, r, p, rng)))
        if "references" in feats:
            steps.append(("references", lambda p: check_references(gm, work, name, r, p, rng)))
        if "deploys" in feats:
            steps.append(("deploys", lambda p: check_deploys(gm, work, name, r, rng)))
        if "generate" in feats and name in GENERATE:
            steps.append(("generate", lambda p: check_generate(gm, work, name, r)))
        if "contracts" in feats and r.get("contracts"):
            steps.append(("contracts", lambda p: check_contracts(gm, work, name, r)))
        if "credentials" in feats:
            steps.append(("credentials", lambda p: check_credentials(gm, work, name, r)))
        if "snapshots" in feats:
            steps.append(("snapshots", lambda p: check_snapshots(gm, work, name, r, rng)))
        if "similar" in feats:
            steps.append(("similar", lambda p: check_similar(gm, work, name, r, p, rng)))
        if "migrations" in feats and name in MIGRATIONS:
            steps.append(("migrations", lambda p: check_migrations(gm, work, name, r, p)))
        if "build-caches" in feats:
            steps.append(("build_caches", lambda p: check_build_caches(gm, work, name, r)))
        if "config" in feats:
            steps.append(("config", lambda p: check_config(gm, work, name, r)))
        fz = [f for f in ("ready", "failures") if f in feats]
        if fz and r.get("forge"):
            steps.append(("forge", lambda p: check_forge(gm, work, name, r, p, fz)))
        for key, fn in steps:
            log(name, key, "…")
            t0 = time.time()
            try:
                out = with_port(fn)
                results[key].append(out)
                log(name, key, "done in", round(time.time() - t0), "s", "pass" if out and out.get("pass") else "")
            except Exception as e:  # noqa: BLE001
                results["errors"].append({"repo": name, "step": key, "error": str(e)[:800]})
                log(name, key, "FAILED:", str(e)[:300])

    big = [n for n in names if "breaks" not in repos[n]["checks"]]
    small = [n for n in names if n not in big]
    threads = []
    sem = threading.Semaphore(max(1, args.jobs))

    def guarded(n):
        with sem:
            one(n)

    for n in small:
        t = threading.Thread(target=guarded, args=(n,), daemon=True)
        t.start()
        threads.append(t)
    for t in threads:
        t.join()
    for n in big:
        one(n)

    RESULTS.mkdir(exist_ok=True)
    out = RESULTS / f"{STAMP}.json"
    out.write_text(json.dumps(results, indent=1, default=str))
    md = md_summary(results)
    (RESULTS / "latest.md").write_text(md + "\n")
    print(md)
    if results["errors"]:
        print("\nErrors:")
        for e in results["errors"]:
            print(f"- {e['repo']} {e['step']}: {e['error'][:300]}")
    print(f"\nwrote {out}")


STAMP = ""

if __name__ == "__main__":
    main()
