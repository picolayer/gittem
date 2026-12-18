"""B5 for gittem: seed notes on symbols at OLD, check them at NEW, judge against git + Python ast.

  python3 b5_gittem.py REPO OLD NEW SEED PLAN OUT.jsonl [--watch body]
PLAN: unchanged,cosmetic,body_changed,moved,deleted counts, e.g. 5,2,5,4,4 (round 1's).
The truth and the picking are round 1's (bench/context/harness/b5.py), so the same SEED and PLAN
on the same window give the same anchors.
"""
import ast, json, os, random, re, subprocess, sys, time
from pathlib import Path

GM = os.environ.get("GM", "gm")


def git(r, *a):
    return subprocess.run(["git", "-C", str(r), "-c", "core.fsmonitor=false", *a], capture_output=True, text=True, env=dict(os.environ, GIT_OPTIONAL_LOCKS="0")).stdout


def defs(src):
    out = {}
    try:
        tree = ast.parse(src)
    except SyntaxError:
        return out
    lines = src.splitlines()

    def walk(node, prefix):
        for n in ast.iter_child_nodes(node):
            if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                q = prefix + n.name
                start = (n.decorator_list[0].lineno if n.decorator_list else n.lineno) - 1
                raw = "\n".join(lines[start:n.end_lineno])
                try:
                    norm = ast.dump(n, include_attributes=False).replace(f"name='{n.name}'", "name='_'", 1)
                except Exception:
                    norm = raw
                out[q] = (norm, raw)
                if isinstance(n, ast.ClassDef):
                    walk(n, q + ".")
    walk(tree, "")
    return out


_cache = {}


def cdefs(r, rev, path):
    if (rev, path) not in _cache:
        _cache[(rev, path)] = defs(git(r, "show", f"{rev}:{path}"))
    return _cache[(rev, path)]


def truth(r, old, new, path, q, renames):
    a = cdefs(r, old, path).get(q)
    newpath = renames.get(path, path)
    b_all = cdefs(r, new, newpath)
    if q in b_all:
        if newpath != path:
            return "moved", f"{newpath}#{q}"
        if b_all[q][1] == a[1]:
            return "unchanged", f"{newpath}#{q}"
        return ("cosmetic" if b_all[q][0] == a[0] else "body_changed"), f"{newpath}#{q}"
    for oq, v in b_all.items():
        if v[0] == a[0]:
            return "moved", f"{newpath}#{oq}"
    name = q.split(".")[-1]
    # Round 1 ran on Linux, where `\b` works in git grep -E; this means the same on macOS.
    hits = git(r, "grep", "-l", "-E", rf"(def|class) {re.escape(name)}([^A-Za-z0-9_]|$)", new, "--", "*.py").split()
    for h in hits:
        f = h.split(":", 1)[1]
        for oq, v in cdefs(r, new, f).items():
            if v[0] == a[0]:
                return "moved", f"{f}#{oq}"
    return "deleted", None


def main():
    repo, old, new, seed, plan_s, out = sys.argv[1:7]
    watch = sys.argv[8] if len(sys.argv) > 8 and sys.argv[7] == "--watch" else None
    work = Path(out).with_suffix(".work")
    subprocess.run(["rm", "-rf", str(work)])
    subprocess.run(["git", "clone", "-q", "--shared", "--no-checkout", repo, str(work)], check=True)
    r = work
    git(r, "checkout", "-q", "-f", old)
    changed = [l.split("\t") for l in git(r, "diff", "--name-status", "-M", old, new, "--", "*.py").splitlines()]
    renames = {c[1]: c[2] for c in changed if c[0].startswith("R")}
    cand = {"unchanged": [], "cosmetic": [], "body_changed": [], "moved": [], "deleted": []}
    files = [c[1] for c in changed if c[0][0] in "MRD" and "/tests/" not in c[1] and not c[1].startswith("tests/")]
    rng = random.Random(int(seed))
    for f in files:
        for q in cdefs(r, old, f):
            kind, where = truth(r, old, new, f, q, renames)
            cand[kind].append((f, q, where))
    for k in cand:
        rng.shuffle(cand[k])
    plan = dict(zip(["unchanged", "cosmetic", "body_changed", "moved", "deleted"], map(int, plan_s.split(","))))
    picked, refused = [], []
    env = dict(os.environ, GITTEM_AGENT="b5")
    for k, n in plan.items():
        got = 0
        for (f, q, where) in cand[k]:
            if got >= n:
                break
            args = [GM, "notes", "--repo", str(r), "add", f"{f}#{q}", "-m", f"b5 note {len(picked)} on {q}."]
            if watch:
                args += ["--watch", watch]
            p = subprocess.run(args, capture_output=True, text=True, env=env)
            if p.returncode != 0:
                refused.append((f, q, (p.stderr or p.stdout)[-200:]))
                continue
            nid = p.stdout.split(":", 1)[0].rsplit("/", 1)[-1][:-3]
            picked.append((k, f, q, where, nid))
            got += 1
    print("candidates", {k: len(v) for k, v in cand.items()}, "picked", len(picked), "refused", refused, flush=True)
    git(r, "checkout", "-q", "-f", new)
    t = time.time()
    p = subprocess.run([GM, "notes", "--repo", str(r), "check", "--json"], capture_output=True, text=True)
    secs = time.time() - t
    res = {x["id"]: x for x in json.loads(p.stdout)["notes"]}
    rows = []
    for (k, f, q, where, nid) in picked:
        x = res.get(nid, {})
        st, to = x.get("state"), x.get("moved_to")
        if k == "unchanged":
            v = "correct" if st == "current" else "flagged falsely"
        elif k == "cosmetic":
            v = "correct (text-only change ignored)" if st == "current" else ("flagged (text changed)" if st == "changed" else f"wrong: {st}")
        elif k == "body_changed":
            v = "correct" if st == "changed" and not to else ("missed change" if st == "current" else f"wrong: {st} {to or ''}")
        elif k == "moved":
            v = "correct (followed)" if to == where else ("flagged, not followed" if st in ("orphaned", "changed") and not to else f"wrong: {st} -> {to}")
        else:
            v = "correct (orphaned)" if st == "orphaned" else (f"moved to a wrong symbol ({to})" if to else f"wrong: {st}")
        rows.append(dict(bench="B5", arm="gittem" + (f"+watch={watch}" if watch else ""), repo=Path(repo).name, old=old, new=new, seed=int(seed), note=len(rows),
                         anchor=f"{f}#{q}", truth=k, truth_where=where, state=st, moved_to=to, why=x.get("why"), verdict=v))
    with open(out, "w") as fh:
        for row in rows:
            fh.write(json.dumps(row) + "\n")
    good = sum(1 for row in rows if row["verdict"].startswith("correct"))
    print(f"{good}/{len(rows)} correct; check took {secs:.1f} s")
    for row in rows:
        if not row["verdict"].startswith("correct"):
            print(" ", row["truth"], row["anchor"], "->", row["state"], row["moved_to"] or "", "|", row["why"], "|", row["verdict"])


if __name__ == "__main__":
    main()
