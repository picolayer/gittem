#!/usr/bin/env python3
"""Evaluate change-impact test selection on a repo's real history.

For recent commits that change both source and test files, the commit's source changes alone go
to gittem (`/code/changes?rev=…&sources_only=1`), with the index at that commit. A good selection
contains the test files the author changed in the same commit (recall) while selecting few of
all tests (selection size). Compared with running every test, and with a filename heuristic
(`foo.py` → `test_foo.py`, `foo.test.ts`, …).

It checks out commits, so point it at a throwaway clone:

    git clone ~/src/big /tmp/big-hist
    python3 bench/impact_real.py --gm target/release/gm --repo /tmp/big-hist --commits 40 --out r.json
"""
import argparse, json, os, re, shutil, statistics, subprocess, sys, tempfile, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from run import Hub, free_port  # noqa: E402

CODE = (".py", ".rs", ".go", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs")


def is_test(p: str) -> bool:
    low = p.lower()
    f = low.rsplit("/", 1)[-1]
    in_dir = any(d in ("tests", "test", "__tests__", "spec", "e2e", "testing") for d in low.split("/")[:-1])
    named = f.startswith("test_") or f.endswith(("_test.py", "_test.go", "_test.rs")) or any(m in f for m in (".test.", ".spec.", ".e2e.")) or f == "conftest.py"
    return f.endswith(CODE) and (named or in_dir)


def git(repo: Path, *args: str) -> str:
    return subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, check=True).stdout


def stem(p: str) -> str:
    f = p.rsplit("/", 1)[-1]
    f = re.sub(r"\.(test|spec|e2e)(?=\.)", "", f)
    f = f.rsplit(".", 1)[0]
    return re.sub(r"^test_|_test$", "", f)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--gm", required=True)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--commits", type=int, default=40)
    ap.add_argument("--scan", type=int, default=1500, help="recent commits to scan for candidates")
    ap.add_argument("--skip", type=int, default=0, help="skip this many qualifying commits (held-out evaluation)")
    ap.add_argument("--depth", type=int, default=2)
    ap.add_argument("--no-mentions", action="store_true", help="disable selecting tests that mention a changed module")
    ap.add_argument("--out")
    a = ap.parse_args()
    repo = Path(a.repo).resolve()
    start_ref = git(repo, "rev-parse", "HEAD").strip()

    # Candidates: non-merge commits changing at least one source and one test code file.
    cands = []
    log = git(repo, "log", "--no-merges", f"-{a.scan}", "--name-status", "--no-renames", "--format=@%H")
    for block in log.split("@")[1:]:
        lines = block.strip().splitlines()
        sha, files = lines[0], [l.split("\t") for l in lines[1:] if "\t" in l]
        live = [p for st, p in files if st != "D"]
        src = [p for p in live if p.endswith(CODE) and not is_test(p)]
        tests = [p for p in live if is_test(p) and not p.endswith("conftest.py")]
        if src and tests and len(src) <= 40:
            cands.append((sha, src, tests))
        if len(cands) >= a.commits + a.skip:
            break

    cands = cands[a.skip:]
    home = Path(tempfile.mkdtemp(prefix="gm-impact-real-")); (home / "logs").mkdir()
    hub = Hub(Path(a.gm).resolve(), home, repo, free_port(7740), home / "logs")
    rows = []
    try:
        hub.start()
        for sha, src, truth_all in cands:
            git(repo, "checkout", "-q", "--detach", sha)
            t = time.perf_counter(); hub.post("/code/reindex", {}); t_idx = time.perf_counter() - t
            t = time.perf_counter()
            r = hub.get(f"/code/changes?rev={sha}&depth={a.depth}&sources_only=true&mentions={'false' if a.no_mentions else 'true'}")
            t_imp = time.perf_counter() - t
            indexed = {f["path"] for f in hub.get("/code/files")}
            truth = [p for p in truth_all if p in indexed]
            if not truth:
                continue
            pred = set(r["tests"])
            all_tests = r["tests_total"]
            stems = {stem(p) for p in src}
            heur = {p for p in indexed if is_test(p) and stem(p) in stems}
            rows.append({
                "sha": sha[:10], "src_files": len(src), "truth": truth,
                "selected": len(pred), "tests_total": all_tests,
                "recall": sum(p in pred for p in truth) / len(truth),
                "missed": [p for p in truth if p not in pred],
                "heuristic_selected": len(heur), "heuristic_recall": sum(p in heur for p in truth) / len(truth),
                "changed_symbols": sum(len(c["symbols"]) for c in r["changed"]),
                "impacted": r["impacted_total"], "reindex_s": round(t_idx, 3), "analyze_s": round(t_imp, 3),
            })
            x = rows[-1]
            print(f"{x['sha']} src {x['src_files']:>2} truth {len(truth):>2}  gittem: {x['selected']:>4}/{all_tests} recall {x['recall']:.2f}"
                  f"  heuristic: {x['heuristic_selected']:>3} recall {x['heuristic_recall']:.2f}  reindex {t_idx:.2f}s analyze {t_imp:.2f}s", flush=True)
    finally:
        hub.stop()
        shutil.rmtree(home, ignore_errors=True)
        git(repo, "checkout", "-q", start_ref)
    if not rows:
        print("no qualifying commits"); return
    med = lambda k: statistics.median(r[k] for r in rows)
    mean = lambda k: statistics.mean(r[k] for r in rows)
    summary = {
        "commits": len(rows),
        "gittem_mean_recall": round(mean("recall"), 3),
        "gittem_full_recall_share": round(sum(r["recall"] == 1 for r in rows) / len(rows), 3),
        "gittem_median_selected": med("selected"),
        "gittem_median_selected_share": round(statistics.median(r["selected"] / r["tests_total"] for r in rows), 4),
        "heuristic_mean_recall": round(mean("heuristic_recall"), 3),
        "heuristic_median_selected": med("heuristic_selected"),
        "all_tests_median": med("tests_total"),
        "median_reindex_s": med("reindex_s"), "median_analyze_s": med("analyze_s"),
    }
    print(json.dumps(summary, indent=1))
    if a.out:
        Path(a.out).write_text(json.dumps({"summary": summary, "rows": rows}, indent=1))


if __name__ == "__main__":
    main()
