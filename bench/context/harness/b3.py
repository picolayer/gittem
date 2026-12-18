"""B3 Code for an issue: SWE-bench Verified tasks (sealed in data/b3_tasks.json; round 3, with
CTX_ROUND=r3: SWE-bench Verified and Multilingual tasks in data/r3/b3_tasks.json).

  python3 b3.py ARM [REPO]
For each task: check out the base commit in the arm's own copy, bring the index up to date
(incremental where the tool offers it), query the arm's best free-text retrieval with the issue
text, and score the files in order of first appearance against the gold patch's non-test code files.
"""
import json, os, subprocess, sys, time
from pathlib import Path

import arms, common, b3_lib
from common import emit, CTX

REPO_OF = {"django/django": "django", "pytest-dev/pytest": "pytest"}
TASK_TIMEOUT = common.TIMEOUT


def main():
    arm = sys.argv[1]
    # One run per arm at a time (two lanes may both reach the same arm): wait for the other.
    import fcntl
    lock = open(common.results_path(f".b3-{arm}.lock"), "a") if common.results_path("").exists() else None
    if lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
    only = sys.argv[2] if len(sys.argv) > 2 else None
    tasks = json.load(open(common.data_path("b3_tasks.json")))
    a = arms.get(arm)
    done = set()
    out = common.results_path("b3.jsonl")
    if out.exists():
        for l in out.read_text().splitlines():
            d = json.loads(l)
            if d.get("arm", "").split("+")[0] == arm:
                done.add((d["arm"], d["instance_id"]))
    current = None
    try:
        for t in tasks:
            repo = t.get("name") or REPO_OF[t["repo"]]
            if only and repo != only:
                continue
            if os.environ.get("B3_SPLIT") and t.get("split") != os.environ["B3_SPLIT"]:
                continue
            labels = [arm] + (["gittem+ids"] if arm == "gittem" else []) + (["gortex+explore"] if arm == "gortex" else [])
            if all((l, t["instance_id"]) in done for l in labels) and not os.environ.get("B3_REDO"):
                continue
            r = common.fresh_copy(repo, arm)
            first = current != repo
            if first:
                a.stop()
                current = repo
            # The first update in a repository may be a full index: it gets the index timeout.
            common.TIMEOUT = int(os.environ.get("CTX_INDEX_TIMEOUT", common.TIMEOUT)) if first else TASK_TIMEOUT
            subprocess.run(["git", "-C", str(r), "checkout", "-q", "-f", t["base_commit"]], check=True)
            t0 = time.perf_counter()
            try:
                # Round 1 ran B1 first, so every arm already had an index. Without one, the first
                # update is the arm's full index (codegraph's sync and repowise's update need it).
                if first and a.index_paths(r) and not any(Path(x).exists() for x in a.index_paths(r)):
                    a.start(r) if arm in ("gortex", "cbm") else None
                    a.sh(a.index_cmd(r), cwd=r)
                if arm == "gittem":
                    upd = a.update(r)
                elif arm == "gortex":
                    a.start(r)
                    upd = a.update(r)
                elif arm == "cbm":
                    a.start()
                    upd = a.update(r)
                else:
                    upd = a.update(r)
            except Exception as e:
                upd, upd_err = None, repr(e)[:300]
            else:
                upd_err = None
            common.TIMEOUT = TASK_TIMEOUT
            variants = [(arm, a.search)]
            if arm == "gittem":
                variants.append(("gittem+ids", a.search_ids))
            if arm == "gortex":
                variants.append(("gortex+explore", a.explore))
            for label, fn in variants:
                if (label, t["instance_id"]) in done and not os.environ.get("B3_REDO"):
                    continue
                try:
                    if label == "plain":
                        files, info = fn(r, t["problem_statement"])
                    else:
                        files, info = fn(r, t["problem_statement"])
                    files = b3_lib.dedup([b3_lib.norm(f, r) for f in files])
                    sc = b3_lib.score(files, t["gold_files"])
                    err = None
                except Exception as e:
                    files, info, sc, err = [], {}, b3_lib.score([], t["gold_files"]), repr(e)[:500]
                extra = {"lang": t["lang"], "split": t["split"]} if "split" in t else {}
                emit("b3.jsonl", bench="B3", arm=label, arm_version=a.version(), repo=repo, commit=t["base_commit"], **extra,
                     instance_id=t["instance_id"], gold=t["gold_files"], top10=files[:10], update_s=round(upd, 2) if upd is not None else None,
                     error=err, update_error=upd_err, info={k: v for k, v in (info or {}).items() if k in ("ids", "terms", "s", "mode", "exit", "chars", "n")}, **sc)
    finally:
        a.stop()


if __name__ == "__main__":
    main()
