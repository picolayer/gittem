#!/usr/bin/env python3
"""Compare two gm binaries on one repository: the same questions must get the same answers, for
less memory and no more time. For changes to how the index is stored.

    python3 bench/index_compare.py --old /tmp/gm-main --new target/release/gm --repo ~/src/django \\
        --work /tmp/compare --rounds 3 --out django.json

Works on a copy of the repository (in --work), with a commit and an uncommitted edit made the same
way each time.

With --old-memory and --new-memory the hubs get a `memory` setting (`256 MB`, `4 GB`), so one binary
can be compared with itself given more and less.

One hub runs at a time, the binaries in turn for --rounds rounds, so other work on the machine
slows both alike. A round takes a cold index, about a thousand queries of every kind the index
answers (--reps times; the first pass fills what is made on first use and isn't timed), one-file
reindexes, and a second start from the parse cache. Memory is the allocator's dirty pages on
macOS and /proc on Linux, once the hub has settled after each of these, and at its peaks.

CPU time is the hub's, per kind of query, the lowest of the rounds.

Answers are compared as whole JSON, without times. Exits 1 when one differs.
"""
import argparse, json, os, re, shutil, statistics, subprocess, sys, tempfile, time
import urllib.error, urllib.parse, urllib.request
from pathlib import Path

CODE = re.compile(r"\.(rs|py|tsx?|mts|cts|jsx?|mjs|cjs|go|cs|java|kts?|rb|php|c|h)$")
SKIP = re.compile(r"(^|/)(\.[^/]*|node_modules|target|dist|build|vendor|__pycache__|venv|generated)/")
# Fields that say when or how long, or which commit of the copy, not what.
TIMES = {"ms", "index", "duration_ms", "indexed_at", "started_at", "checked_at", "scanned_at", "took_ms", "built_at",
         "cache_hits", "reparsed", "generated_at", "at", "added_at", "age_ms", "computed_at"}
QUESTIONS = [
    "where is the configuration file read and validated", "how are errors reported to the user",
    "retry a request after a timeout", "parse command line arguments", "how do tests set up the database",
    "cache invalidation when a file changes", "authentication token is checked", "convert a date to a string",
    "why does startup take so long", "TypeError: cannot read property of undefined", "sort results by name",
    "http handler returns 404", "watch files for changes", "how is a plugin loaded", "lock held too long deadlock",
    "write output atomically", "unicode text is cut in the middle", "validate form fields", "schema migration",
    "render the list of items", "timezone aware datetime", "memory leak in the scheduler", "logging level",
]
PATTERNS = ["return $A", "if ($A) { $$$B }", "$A.close()", "len($A)", "$A.unwrap()", "func $F($$$A) error { $$$B }"]


def git(repo, *a):
    env = dict(os.environ, GIT_AUTHOR_DATE="2026-01-01T00:00:00Z", GIT_COMMITTER_DATE="2026-01-01T00:00:00Z")
    return subprocess.run(["git", "-C", str(repo), "-c", "user.name=bench", "-c", "user.email=bench@example.invalid",
                           "-c", "commit.gpgsign=false", *a], capture_output=True, text=True, check=True, env=env).stdout


def edit(repo, files, tag):
    """A statement added after the first few headers of functions in each file."""
    for f in files:
        p, out, n = repo / f, [], 0
        for line in p.read_text(errors="replace").splitlines(keepends=True):
            out.append(line)
            if n < 3 and re.match(r"\s*(export |public |pub |async |static )*(def|func|fn|function) .*[{:]\s*$", line):
                pad = re.match(r"\s*", line).group(0) + "    "
                stop = ";" if CODE.search(f).group(1) not in ("py", "go", "rb") else ""
                out.append(f"{pad}gm_{tag}_{n} = 1{stop}\n")
                n += 1
        p.write_text("".join(out))


def prepare(src, dst):
    """The copy: the source's files, one commit that edits some, and an uncommitted edit."""
    if not dst.exists():
        clone = ["cp", "-cR"] if sys.platform == "darwin" else ["cp", "-r", "--reflink=auto"]
        subprocess.run([*clone, str(src), str(dst)], check=True)
    git(dst, "checkout", "-q", "-f", "-B", "bench-compare")
    if "bench edit" not in git(dst, "log", "-1", "--format=%s"):
        files = [f for f in git(dst, "ls-files").splitlines() if CODE.search(f) and not SKIP.search(f)]
        big = [f for f in files if 2_000 < (dst / f).stat().st_size < 60_000]
        edit(dst, big[:: max(1, len(big) // 8)][:8], "one")
        git(dst, "commit", "-qam", "bench edit")
        edit(dst, big[5 :: max(1, len(big) // 5)][:5], "two")
        time.sleep(3)  # past the window in which the index doesn't trust a file's time
        git(dst, "stash", "-q")
    git(dst, "stash", "apply", "-q")
    return dst


class Hub:
    def __init__(self, gm, repo, home, port):
        self.url, self.repo = f"http://127.0.0.1:{port}", repo
        self.log = open(home / "hub.log", "a")
        env = dict(os.environ, GITTEM_HOME=str(home), GITTEM_DIAGNOSTICS="off", GITTEM_FETCH="off", GITTEM_HUB=self.url,
                   GITTEM_TOKEN="bench", GITTEM_SECRETS_KEYSTORE="file", MallocStackLogging=os.environ.get("BENCH_STACKS", ""))
        if not os.environ.get("BENCH_STACKS"):
            env.pop("MallocStackLogging")
        self.p = subprocess.Popen([str(gm), "hub", "--listen", f"127.0.0.1:{port}", "--repo", str(repo), "--name", "bench",
                                   "--token", "bench"], cwd=repo, env=env, stdin=subprocess.DEVNULL, stdout=self.log,
                                  stderr=subprocess.STDOUT)
        end = time.time() + 900
        while time.time() < end:
            if self.p.poll() is not None:
                raise RuntimeError(f"hub exited: {(home / 'hub.log').read_text()[-800:]}")
            try:
                ps = json.loads(self.call("GET", "/api/projects")[0])["projects"]
                if ps and ps[0]["status"] == "ready":
                    self.index_ms = ps[0]["summary"]["duration_ms"]
                    self.summary = ps[0]["summary"]
                    return
            except (urllib.error.URLError, OSError):
                pass
            time.sleep(0.1)
        raise RuntimeError("no index in 15 minutes")

    def call(self, method, path, body=None):
        req = urllib.request.Request(self.url + path, method=method, data=None if body is None else json.dumps(body).encode(),
                                     headers={"Authorization": "Bearer bench", "content-type": "application/json"})
        t = time.perf_counter()
        try:
            with urllib.request.urlopen(req, timeout=300) as r:
                raw = r.read()
        except urllib.error.HTTPError as e:
            raw = json.dumps({"status": e.code, "error": e.read().decode(errors="replace")}).encode()
        return raw, (time.perf_counter() - t) * 1000

    def memory(self):
        """(now, peak) in MB, as the system counts them."""
        if sys.platform == "darwin":
            out = subprocess.run(["footprint", str(self.p.pid)], capture_output=True, text=True).stdout
            unit = {"KB": 1 / 1024, "MB": 1, "GB": 1024, "B": 1 / 1048576}
            get = lambda k: next((round(float(m[1]) * unit[m[2]]) for m in [re.search(k + r": ([\d.]+) (\w+)", out)] if m), 0)
            # The footprint misses pages used again after they were given back, so what is now is the
            # allocator's dirty and swapped pages.
            zones = subprocess.run(["vmmap", "--summary", str(self.p.pid)], capture_output=True, text=True).stdout
            size = lambda t: float(t[:-1]) * {"K": 1 / 1024, "M": 1, "G": 1024}[t[-1]]
            heap = [l.split() for l in zones.splitlines() if l.startswith("DefaultMallocZone")]
            now = round(sum(size(l[3]) + size(l[4]) for l in heap)) or get("phys_footprint")
            return now, max(now, get("phys_footprint_peak"))
        s = Path(f"/proc/{self.p.pid}/status").read_text()
        return tuple(int(re.search(k + r":\s+(\d+)", s)[1]) // 1024 for k in ("VmRSS", "VmHWM"))

    def settle(self):
        """Memory once the work after an index is done: the same three times, 2 s apart."""
        seen = []
        for _ in range(60):
            seen.append(self.memory()[0])
            if len(seen) > 4 and max(seen[-4:]) - min(seen[-4:]) <= max(3, seen[-1] // 100):
                break
            time.sleep(2)
        return seen[-1]

    def cpu(self):
        """CPU seconds the hub has used. Unlike a query's time, other work hardly changes it."""
        *hours, minutes, seconds = subprocess.run(["ps", "-o", "time=", "-p", str(self.p.pid)],
                                                  capture_output=True, text=True).stdout.strip().split(":")
        return int(hours[0] if hours else 0) * 3600 + int(minutes) * 60 + float(seconds)

    def stop(self):
        self.p.terminate()
        try:
            self.p.wait(10)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.p.wait()


def strip(v):
    if isinstance(v, dict):
        return {k: strip(x) for k, x in v.items() if k not in TIMES}
    return [strip(x) for x in v] if isinstance(v, list) else v


def plan(hub):
    """The fixed queries: (kind, method, path, body), picked from the repository's own files and names."""
    q = lambda **k: "?" + urllib.parse.urlencode(k)
    some = lambda xs, n: xs[:: max(1, len(xs) // n)][:n]
    files = sorted((f for f in json.loads(hub.call("GET", "/api/code/files")[0]) if f["symbols"]), key=lambda f: f["path"])
    out = [("overview", "GET", p, None) for p in (
        "/api/code/summary", "/api/code/files", "/api/code/files?tests=false", "/api/code/symbols?limit=100",
        "/api/code/graph")]
    out += [("derived", "GET", p, None) for p in (
        "/api/services", "/api/deadcode", "/api/comments", "/api/design", "/api/rules", "/api/docs/check", "/api/coverage")]
    top = sorted({f["path"].split("/")[0] for f in files if "/" in f["path"]})
    two = sorted({"/".join(f["path"].split("/")[:2]) for f in files if f["path"].count("/") > 1})
    for d in ["", *some(top, 10), *some(two, 20)]:
        out += [("graph", "GET", "/api/code/graph" + q(dir=d, tests=t), None) for t in ("true", "false")]
        out += [("map", "GET", "/api/code/map" + q(dir=d, budget=b, tests=t), None) for b, t in ((8000, "false"), (60000, "true"))]
    syms = []
    for f in some(files, 120):
        path = "/api/code/file" + q(path=f["path"])
        out.append(("file", "GET", path, None))
        syms += some(json.loads(hub.call("GET", path)[0])["symbols"], 3)
    used = sorted(files, key=lambda f: (-f["fan_in"], f["path"]))
    for f in used[:25]:
        syms += some(json.loads(hub.call("GET", "/api/code/file" + q(path=f["path"]))[0])["symbols"], 4)
    for s in some(syms, 220):
        i = urllib.parse.quote(s["id"], safe="")
        out += [("symbol", "GET", f"/api/code/symbols/{i}", None),
                ("references", "GET", f"/api/code/references/{i}?limit=1000&all=true", None),
                ("references", "GET", f"/api/code/references/{i}", None)]
    for s in some(syms, 70):
        n = s["name"]
        out += [("search", "GET", "/api/code/symbols" + q(q=x, limit=50, tests=t), None)
                for x, t in ((n, "true"), (n[: max(2, len(n) // 2)], "false"), (n[::2], "true"))]
    prose = [s["doc"] for s in syms if s.get("doc")]
    for text in QUESTIONS + some(prose, 40) + [f"{s.get('container') or ''}.{s['name']} fails in {s['path']}" for s in some(syms, 30)]:
        out.append(("explore", "POST", "/api/code/explore", {"q": text, "limit": 20, "budget": 6000}))
    out += [("search", "GET", "/api/code/symbols" + q(q=t, limit=30), None) for t in QUESTIONS[:10]]
    out += [("ast", "GET", "/api/code/ast" + q(pattern=p, limit=200), None) for p in PATTERNS]
    out += [("impact", "GET", "/api/code/changes" + q(**k), None) for k in (
        {}, {"deploys": "true"}, {"base": "HEAD~1"}, {"rev": "HEAD"}, {"rev": "HEAD", "depth": 4, "mentions": "false"})]
    for f in some(files, 25):
        out.append(("context", "POST", "/api/context", {"moment": "read", "path": str(hub.repo / f["path"]), "cwd": str(hub.repo)}))
        out.append(("why", "GET", "/api/why" + q(path=f["path"]), None))
    return out


def fresh_home(work):
    return Path(tempfile.mkdtemp(prefix="hub-", dir=work))


def reindexes(hub, victim, times):
    """How long the hub takes to reindex after an edit to one file."""
    before, stat = victim.read_bytes(), victim.stat()
    out = []
    for i in range(times):
        victim.write_bytes(before + b"\n" * (i + 1))
        out.append(json.loads(hub.call("POST", "/api/code/reindex")[0])["duration_ms"])
        time.sleep(1)
    victim.write_bytes(before)
    os.utime(victim, ns=(stat.st_atime_ns, stat.st_mtime_ns))
    return out


def one_run(gm, repo, port, work, queries, victim, reps, memory=None):
    """A round of one binary: what it measured, its times by kind of query, and its answers."""
    home, r, times, answers, cpu = fresh_home(work), {}, {}, [], {}
    if memory:
        (home / "resources.yaml").write_text(f"memory: {memory}\n")
    try:
        hub = Hub(gm, repo, home, port)
        try:
            r["files"], r["symbols"], r["cold_ms"] = hub.summary["files"], hub.summary["symbols"], hub.index_ms
            r["settled_mb"], r["start_peak_mb"] = hub.settle(), hub.memory()[1]
            if queries is None:
                queries = plan(hub)
                victim = repo / next(urllib.parse.parse_qs(urllib.parse.urlsplit(q[2]).query)["path"][0]
                                     for q in queries if q[0] == "file")
            doing, at = None, hub.cpu()

            def switch(done, kind):
                nonlocal at
                now = hub.cpu()
                if done:
                    cpu[done] = cpu.get(done, 0) + now - at
                at = now
                return kind

            for rep in range(reps):
                doing = switch(doing, None)
                for kind, method, path, body in queries:
                    if rep and kind != doing:
                        doing = switch(doing, kind)
                    raw, ms = hub.call(method, path, body)
                    if rep:
                        times.setdefault(kind, []).append(ms)
                    else:
                        answers.append(json.dumps(strip(json.loads(raw)), indent=1, sort_keys=True))
            switch(doing, None)
            r["queried_mb"] = hub.settle()
            r["reindex_ms"] = statistics.median(reindexes(hub, victim, 5))
            r["reindexed_mb"], r["peak_mb"] = hub.settle(), hub.memory()[1]
        finally:
            hub.stop()
        hub = Hub(gm, repo, home, port)
        try:
            r["cached_ms"] = hub.index_ms
            r["cached_settled_mb"], r["cached_peak_mb"] = hub.settle(), hub.memory()[1]
        finally:
            hub.stop()
    finally:
        shutil.rmtree(home, ignore_errors=True)
    return r, times, cpu, answers, queries, victim


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--old", required=True)
    ap.add_argument("--new", required=True)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--work", required=True, help="folder for the copy, the hubs' state and differing answers")
    ap.add_argument("--old-memory", help="`memory` setting of the old binary's hub")
    ap.add_argument("--new-memory", help="`memory` setting of the new binary's hub")
    ap.add_argument("--rounds", type=int, default=2, help="rounds of each binary")
    ap.add_argument("--reps", type=int, default=3, help="times each query is asked in a round; the first isn't timed")
    ap.add_argument("--port", type=int, default=7466)
    ap.add_argument("--out")
    a = ap.parse_args()
    work = Path(a.work).resolve()
    work.mkdir(parents=True, exist_ok=True)
    src = Path(a.repo).resolve()
    repo = prepare(src, work / src.name)
    gms = {"old": Path(a.old).resolve(), "new": Path(a.new).resolve()}
    queries = victim = None
    runs, times, cpu, first, differ = {"old": [], "new": []}, {}, {}, None, {}
    for n in range(a.rounds):
        for w in ("old", "new") if n % 2 == 0 else ("new", "old"):
            r, took, used, answers, queries, victim = one_run(gms[w], repo, a.port, work, queries, victim, a.reps,
                                                             a.old_memory if w == "old" else a.new_memory)
            runs[w].append(r)
            for kind, ms in took.items():
                times.setdefault(kind, {}).setdefault(w, []).extend(ms)
            for kind, seconds in used.items():
                cpu.setdefault(kind, {}).setdefault(w, []).append(seconds)
            first = first or answers
            for i, (x, y) in enumerate(zip(first, answers)):
                if x != y:
                    differ[i] = (w, *queries[i])
                    d = work / "differ" / repo.name
                    d.mkdir(parents=True, exist_ok=True)
                    (d / f"{i:04}-first.json").write_text(x)
                    (d / f"{i:04}-{w}.json").write_text(y)
            print(src.name, w, r, flush=True)
    median = {w: {k: statistics.median(r[k] for r in rs) for k in rs[0]} for w, rs in runs.items()}
    p95 = lambda ts: sorted(ts)[int(len(ts) * 0.95)]
    latency = {k: {w: {"n": len(ts), "p50": round(statistics.median(ts), 2), "p95": round(p95(ts), 2)}
                   for w, ts in by.items()} for k, by in times.items()}
    res = {"repo": src.name, "queries": len(queries), "differ": list(differ.values()), "runs": median, "latency_ms": latency,
           "cpu_s": cpu}
    if a.out:
        Path(a.out).write_text(json.dumps(res, indent=1))
    print(f"\n{src.name}: {len(queries)} queries, {len(differ)} answered differently in some round")
    for k in median["old"]:
        print(f"  {k:20} {median['old'][k]:>10} {median['new'][k]:>10}")
    for k, v in latency.items():
        print(f"  {k:12} p50 {v['old']['p50']:>9} {v['new']['p50']:>9}   p95 {v['old']['p95']:>9} {v['new']['p95']:>9}"
              f"   cpu s {min(cpu[k]['old']):>7.2f} {min(cpu[k]['new']):>7.2f}")
    for n, d in list(differ.items())[:20]:
        print("  DIFFERS", n, d)
    sys.exit(1 if differ else 0)


if __name__ == "__main__":
    main()
