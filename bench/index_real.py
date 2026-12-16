#!/usr/bin/env python3
"""Measure the code index on a real repo: cold index, reindex after a one-file edit,
hub memory, and query latency (search, symbol detail). Edits the repo: use a throwaway copy.

    python3 bench/index_real.py --gm target/release/gm --repo /tmp/big-copy --out result.json
"""
import argparse, json, shutil, statistics, subprocess, sys, tempfile, time, urllib.parse
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from run import Hub, free_port  # noqa: E402


def rss_mb(pid: int) -> float:
    out = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return round(int(out) / 1024, 1) if out else 0.0


def timed(fn, n=20):
    ts = []
    for _ in range(n):
        t = time.perf_counter(); fn(); ts.append((time.perf_counter() - t) * 1000)
    return {"p50_ms": round(statistics.median(ts), 2), "max_ms": round(max(ts), 2)}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--gm", required=True); ap.add_argument("--repo", required=True); ap.add_argument("--out")
    ap.add_argument("--names", default="main,config,User,handler,settings,client,Device,parse")
    a = ap.parse_args()
    repo = Path(a.repo).resolve()
    home = Path(tempfile.mkdtemp(prefix="gm-index-real-")); (home / "logs").mkdir()
    hub = Hub(Path(a.gm).resolve(), home, repo, free_port(7720), home / "logs")
    res = {}
    try:
        res["cold_index_s"] = round(hub.start(), 2)
        s = hub.get("/code/summary")
        res["summary"] = {k: s[k] for k in ("files", "symbols", "edges", "duration_ms")}
        res["hub_rss_mb"] = rss_mb(hub.procs["hub"].pid)
        # A file the index actually covers (hidden and ignored paths are skipped).
        victim = repo / next(f["path"] for f in hub.get("/code/files") if f["path"].endswith(".py"))
        reidx = []
        for i in range(3):
            with open(victim, "a") as f:
                f.write(f"\ndef gittem_bench_fn_{i}():\n    return {i}\n")
            t = time.perf_counter(); r = hub.post("/code/reindex", {})
            reidx.append({"s": round(time.perf_counter() - t, 3), "reparsed": r.get("reparsed")})
        res["reindex_after_edit_s"] = reidx
        res["found_new_symbol"] = bool(hub.get("/code/symbols?q=gittem_bench_fn_2&limit=1"))
        names = a.names.split(",")
        res["search"] = timed(lambda: [hub.get(f"/code/symbols?q={urllib.parse.quote(n)}&limit=20") for n in names], 5)
        ids = [hub.get(f"/code/symbols?q={urllib.parse.quote(n)}&limit=1") for n in names]
        ids = [x[0]["id"] for x in ids if x]
        sizes = []
        def detail():
            for i in ids:
                sizes.append(len(hub.get(f"/code/symbols/{urllib.parse.quote(i, safe='')}", raw=True)))
        res["detail"] = timed(detail, 3)
        res["detail_kb_median"] = round(statistics.median(sizes) / 1000, 1) if sizes else None
        res["hub_rss_mb_after"] = rss_mb(hub.procs["hub"].pid)
    finally:
        hub.stop(); shutil.rmtree(home, ignore_errors=True)
        subprocess.run(["git", "-C", str(repo), "checkout", "-q", "."], check=False)
    print(json.dumps(res, indent=1))
    if a.out:
        Path(a.out).write_text(json.dumps(res, indent=1))


if __name__ == "__main__":
    main()
