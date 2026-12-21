#!/usr/bin/env python3
"""Find multi-agent scenarios in a public repository's real history.

Reads merged pull requests from GitHub (read-only GraphQL, through `gh`) and the diffs from a
blobless clone, and writes the pairs where two pieces of work really met:

- collide: two PRs open at the same time changed lines close together in the same file;
- correlate: a PR used a name that another PR, open at the same time or merged shortly before,
  added;
- base-moved: while a PR was open, a commit landed on the base branch close to the lines it
  changed, so the PR had to be brought up to date.

    python3 bench/agents/mine.py --repo pallets/flask --prs 300 --out bench/agents/scenarios/flask.json

Each scenario names the commits to replay; `run.py` turns one into agent tasks. Nothing here runs a
repository's code.
"""

import argparse
import datetime
import json
import os
import re
import subprocess
import sys
from pathlib import Path

NEAR = 25  # lines: hunks this close in the same file count as meeting
DEF = re.compile(
    r"^\+\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:def|class|fn|func(?:\s*\([^)]*\))?|function|struct|enum|trait|interface|type|module)\s+([A-Za-z_]\w{3,})"
    r"|^\+\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_]\w{4,})\s*=\s*(?:async\s*)?\(?"
)
CODE = (".py", ".go", ".rs", ".ts", ".tsx", ".js", ".mjs", ".rb", ".java", ".kt", ".cs", ".php", ".c", ".h")
TESTISH = re.compile(r"(^|/)(tests?|spec|__tests__|testdata|fixtures?)/|_test\.go$|\.test\.|\.spec\.|(^|/)test_[^/]*\.py$")

QUERY = """
query($owner:String!, $name:String!, $after:String) {
  repository(owner:$owner, name:$name) {
    pullRequests(states:MERGED, first:50, after:$after, orderBy:{field:CREATED_AT, direction:DESC}) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number title body createdAt mergedAt baseRefName
        mergeCommit { oid }
        additions deletions changedFiles
      }
    }
  }
}"""


def sh(cmd, cwd=None, check=True):
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    if check and r.returncode:
        raise RuntimeError(f"{' '.join(cmd)}: {r.stderr.strip()[:400]}")
    return r.stdout


def prs(repo, limit):
    owner, name = repo.split("/")
    out, after = [], None
    while len(out) < limit:
        args = ["gh", "api", "graphql", "-f", f"query={QUERY}", "-F", f"owner={owner}", "-F", f"name={name}"]
        if after:
            args += ["-F", f"after={after}"]
        page = json.loads(sh(args))["data"]["repository"]["pullRequests"]
        out += [p for p in page["nodes"] if p.get("mergeCommit")]
        if not page["pageInfo"]["hasNextPage"]:
            break
        after = page["pageInfo"]["endCursor"]
    return out[:limit]


def clone(repo, work):
    d = work / "src" / repo.replace("/", "__")
    if not d.exists():
        d.parent.mkdir(parents=True, exist_ok=True)
        # A full clone: deciding whether a name is new reads old trees (`git grep`).
        sh(["git", "clone", "-q", "--no-checkout", f"https://github.com/{repo}", str(d)])
    else:
        sh(["git", "fetch", "-q", "origin"], cwd=d)
    return d


def hunks(d, oid):
    """{path: [(start, end)]} of the lines the commit changed, on its first parent's side, and the
    names it added."""
    out = sh(["git", "diff", "-U0", "--no-color", f"{oid}^1", oid], cwd=d, check=False)
    files, names, path = {}, set(), None
    for line in out.splitlines():
        if line.startswith("+++ "):
            path = line[6:] if line.startswith("+++ b/") else None
        elif line.startswith("@@") and path:
            m = re.match(r"@@ -(\d+)(?:,(\d+))? ", line)
            if m:
                a, n = int(m.group(1)), int(m.group(2) or 1)
                files.setdefault(path, []).append((a, a + max(n, 1)))
        elif path and path.endswith(CODE) and not TESTISH.search(path):
            m = DEF.match(line)
            if m:
                names.add(m.group(1) or m.group(2))
    return files, names


def added_lines(d, oid):
    out = sh(["git", "diff", "-U0", "--no-color", f"{oid}^1", oid], cwd=d, check=False)
    return [l[1:] for l in out.splitlines() if l.startswith("+") and not l.startswith("+++")]


def meet(a, b):
    """Files and line ranges where two changes come within NEAR lines of each other."""
    out = []
    for path in set(a) & set(b):
        if not path.endswith(CODE) or TESTISH.search(path):
            continue
        for x0, x1 in a[path]:
            for y0, y1 in b[path]:
                if x0 - NEAR <= y1 and y0 - NEAR <= x1:
                    out.append({"path": path, "a": [x0, x1], "b": [y0, y1]})
    return out


def new_names(d, oid, names):
    """The names the commit defines that its first parent has nowhere."""
    out = set()
    for n in names:
        r = subprocess.run(["git", "grep", "-q", "-w", n, f"{oid}^1"], cwd=d, capture_output=True)
        if r.returncode == 1:
            out.add(n)
    return out


def t(s):
    return datetime.datetime.fromisoformat(s.replace("Z", "+00:00"))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--repo", required=True, help="owner/name on GitHub")
    ap.add_argument("--prs", type=int, default=300, help="merged PRs to read, newest first")
    ap.add_argument("--max-files", type=int, default=15, help="leave out PRs changing more files")
    ap.add_argument("--work", default=os.environ.get("GM_AGENTS_DIR", "/tmp/gm-agents"))
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    work = Path(args.work)
    d = clone(args.repo, work)
    ps = [p for p in prs(args.repo, args.prs) if 0 < p["changedFiles"] <= args.max_files]
    print(f"{len(ps)} merged PRs of 1–{args.max_files} files", file=sys.stderr)
    info = {}
    for p in ps:
        oid = p["mergeCommit"]["oid"]
        try:
            files, names = hunks(d, oid)
        except RuntimeError:
            continue
        info[p["number"]] = {"pr": p, "files": files, "names": new_names(d, oid, names)}
    nums = sorted(info)
    collide, correlate, moved = [], [], []
    for i, x in enumerate(nums):
        A = info[x]
        a0, a1 = t(A["pr"]["createdAt"]), t(A["pr"]["mergedAt"])
        for y in nums[i + 1:]:
            B = info[y]
            b0, b1 = t(B["pr"]["createdAt"]), t(B["pr"]["mergedAt"])
            overlap = a0 < b1 and b0 < a1
            if not overlap:
                continue
            m = meet(A["files"], B["files"])
            if m:
                collide.append({"kind": "collide", "a": x, "b": y, "meets": m[:5]})
            for first, second in ((A, B), (B, A)):
                if not first["names"]:
                    continue
                text = "\n".join(added_lines(d, second["pr"]["mergeCommit"]["oid"]))
                used = sorted(n for n in first["names"] if re.search(rf"\b{re.escape(n)}\b", text))
                if used and t(first["pr"]["mergedAt"]) <= t(second["pr"]["mergedAt"]):
                    correlate.append({"kind": "correlate", "provides": first["pr"]["number"],
                                      "uses": second["pr"]["number"], "names": used[:10]})
    # Base moved: main commits (any PR) merged while a PR was open, close to its lines.
    for x in nums:
        A = info[x]
        a0, a1 = t(A["pr"]["createdAt"]), t(A["pr"]["mergedAt"])
        hits = []
        for y in nums:
            if y == x:
                continue
            B = info[y]
            if a0 < t(B["pr"]["mergedAt"]) < a1:
                m = meet(A["files"], B["files"])
                if m:
                    hits.append({"commit": B["pr"]["mergeCommit"]["oid"], "pr": y, "meets": m[:3]})
        if hits:
            moved.append({"kind": "base-moved", "pr": x, "main_moves": hits[:5]})
    brief = {n: {k: info[n]["pr"][k] for k in ("number", "title", "createdAt", "mergedAt", "baseRefName",
                                               "additions", "deletions", "changedFiles")}
             | {"merge_commit": info[n]["pr"]["mergeCommit"]["oid"], "files": sorted(info[n]["files"]),
                "body": (info[n]["pr"].get("body") or "")[:4000]}
             for n in nums}
    used_prs = {s.get("a") for s in collide} | {s.get("b") for s in collide} | {s.get("provides") for s in correlate} \
        | {s.get("uses") for s in correlate} | {s["pr"] for s in moved} | {h["pr"] for s in moved for h in s["main_moves"]}
    out = {"repo": args.repo, "mined": datetime.date.today().isoformat(), "prs_read": len(ps),
           "near_lines": NEAR, "collide": collide, "correlate": correlate, "base_moved": moved,
           "prs": {str(n): brief[n] for n in nums if n in used_prs}}
    Path(args.out).parent.mkdir(parents=True, exist_ok=True)
    Path(args.out).write_text(json.dumps(out, indent=1) + "\n")
    print(f"{args.repo}: {len(collide)} collide, {len(correlate)} correlate, {len(moved)} base-moved", file=sys.stderr)


if __name__ == "__main__":
    main()
