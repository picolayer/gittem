#!/usr/bin/env python3
"""Turn mined pairs (`mine.py`) into scenarios `run.py` runs.

    python3 bench/agents/pick.py --mined mined/gin.json --collide 4080,3963 --correlate 4258,4142 \\
        --moved 3963 --out scenarios/pilot.json

Each scenario starts every agent from one base commit: for two pull requests, the older of their
two parents (both are on the default branch, so one contains the other); for a moved base, the
commit before the one that landed near its lines while it was open, with that commit landing on
`main` while the agent works. The task is the pull request's title and description, as the agent would get an issue.
"""

import argparse
import json
import subprocess
from pathlib import Path

# The repository's own tests on the result: its pinned toolchain's install, then its test runner.
# `{base_date}` is the base commit's date, so packages resolve as they did then.
TESTS = {
    "gin-gonic/gin": "go test ./...",
    "honojs/hono": "bun install --frozen-lockfile && bunx vitest --run --project main",
    "pallets/flask": "uv venv -q --python 3.12 && uv pip install -q --exclude-newer {base_date} -r requirements/tests.txt -e . && .venv/bin/python -m pytest -q -p no:cacheprovider",
}


def sh(cmd, cwd):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, check=True).stdout.strip()


def task(pr):
    body = (pr.get("body") or "").strip()
    return f"{pr['title']}\n\n{body}" if body else pr["title"]


def agent(name, pr, branch_prefix="agent"):
    return {"name": name, "pr": pr["number"], "branch": f"{branch_prefix}/{name}-{pr['number']}",
            "merge_commit": pr["merge_commit"], "task": task(pr)}


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--mined", required=True)
    ap.add_argument("--src", required=True, help="the clone mine.py made")
    ap.add_argument("--collide", action="append", default=[], help="A,B: two PRs that changed the same lines")
    ap.add_argument("--correlate", action="append", default=[], help="P,U: U used what P added")
    ap.add_argument("--moved", action="append", default=[], help="PR whose base moved")
    ap.add_argument("--move-at", type=int, default=600, help="seconds into the run a main move lands")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    m = json.loads(Path(args.mined).read_text())
    prs = m["prs"]
    src = args.src
    repo = m["repo"]
    short = repo.split("/")[1]
    out = json.loads(Path(args.out).read_text()) if Path(args.out).exists() else {"scenarios": []}
    have = {s["id"] for s in out["scenarios"]}

    def parent(n):
        return sh(["git", "rev-parse", f"{prs[str(n)]['merge_commit']}^1"], src)

    def older(a, b):
        return sh(["git", "merge-base", a, b], src)

    for pair in args.collide + args.correlate:
        kind = "collide" if pair in args.collide else "correlate"
        a, b = pair.split(",")
        base = older(parent(a), parent(b))
        sid = f"{short}-{kind}-{a}-{b}"
        if sid in have:
            continue
        found = next((s for s in m[kind] if {str(s.get("a", s.get("provides"))), str(s.get("b", s.get("uses")))} == {a, b}), {})
        out["scenarios"].append({
            "id": sid, "repo": repo, "kind": kind, "base": base, "test": TESTS.get(repo),
            "agents": [agent("a", prs[a]), agent("b", prs[b])],
            "upstream": {k: v for k, v in found.items() if k != "kind"},
        })
    for n in args.moved:
        s = next(x for x in m["base_moved"] if str(x["pr"]) == n)
        sid = f"{short}-moved-{n}"
        if sid in have:
            continue
        out["scenarios"].append({
            # Start just before the commit that moved main, so it lands while the agent works.
            "id": sid, "repo": repo, "kind": "base-moved", "base": sh(["git", "rev-parse", f"{s['main_moves'][0]['commit']}^1"], src),
            "test": TESTS.get(repo),
            "agents": [agent("a", prs[n])],
            "main_moves": [{"commit": h["commit"], "pr": h["pr"], "at_s": args.move_at} for h in s["main_moves"][:1]],
            "upstream": {"meets": s["main_moves"][0]["meets"]},
        })
    Path(args.out).parent.mkdir(parents=True, exist_ok=True)
    Path(args.out).write_text(json.dumps(out, indent=1) + "\n")
    print(f"{len(out['scenarios'])} scenarios in {args.out}")


if __name__ == "__main__":
    main()
