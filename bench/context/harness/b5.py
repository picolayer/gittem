"""B5 Notes survive (sgx only: the one arm with notes anchored to code; gittem has none yet).

  python3 b5.py REPO OLD_COMMIT NEW_COMMIT
Seeds one note on each of 20 symbols at OLD, checks out NEW, and records what sgx says about each
note (current / changed / missing, and what `reanchor --dry-run` would do) against the truth taken
from git and the code (Python ast): unchanged, body changed, moved/renamed, deleted.
"""
import ast, json, random, re, subprocess, sys
from pathlib import Path

import arms, common
from common import emit, CTX

SEED = 20261217


def git(r, *a):
    return subprocess.run(["git", "-C", str(r), *a], capture_output=True, text=True).stdout


def defs(src):
    """qualname -> (normalized source, raw source) for functions, methods and classes."""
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
    for oq, v in b_all.items():  # renamed in the same file: same body
        if v[0] == a[0]:
            return "moved", f"{newpath}#{oq}"
    # moved to another file: look for the same name or body anywhere in the package
    name = q.split(".")[-1]
    hits = git(r, "grep", "-l", "-E", rf"(def|class) {re.escape(name)}\b", new, "--", "*.py").split()
    for h in hits:
        f = h.split(":", 1)[1]
        for oq, v in cdefs(r, new, f).items():
            if v[0] == a[0]:
                return "moved", f"{f}#{oq}"
    return "deleted", None


def main():
    repo, old, new = sys.argv[1], sys.argv[2], sys.argv[3]
    a = arms.get("sgx")
    r = common.fresh_copy(repo, "sgx-b5")
    git(r, "checkout", "-q", "-f", old)
    changed = [l.split("\t") for l in git(r, "diff", "--name-status", "-M", old, new, "--", "*.py").splitlines()]
    renames = {c[1]: c[2] for c in changed if c[0].startswith("R")}
    cand = {"unchanged": [], "cosmetic": [], "body_changed": [], "moved": [], "deleted": []}
    files = [c[1] for c in changed if c[0][0] in "MRD" and "/tests/" not in c[1] and not c[1].startswith("tests/")]
    rng = random.Random(SEED)
    for f in files:
        for q in cdefs(r, old, f):
            kind, where = truth(r, old, new, f, q, renames)
            cand[kind].append((f, q, where))
    for k in cand:
        rng.shuffle(cand[k])
    sgx = lambda *args: subprocess.run(a.cli(r) + list(args), env=a.env(), capture_output=True, text=True, timeout=1800)
    sgx("index", "--json")
    plan = {"unchanged": 5, "cosmetic": 2, "body_changed": 5, "moved": 4, "deleted": 4}
    picked, refused = [], []
    for k, n in plan.items():
        got = 0
        for (f, q, where) in cand[k]:
            if got >= n:
                break
            i = len(picked)
            p = sgx("note", "gotcha", f"b5 note {i}: {q}", "--on", f"{f}#{q}", "--body", f"Seeded note {i} on {f}#{q}.")
            if p.returncode != 0:
                refused.append((f, q, (p.stderr or p.stdout)[-200:]))
                continue
            picked.append((k, f, q, where))
            got += 1
    print("candidates", {k: len(v) for k, v in cand.items()}, "picked", len(picked), "refused", len(refused), flush=True)
    accepted = sgx("notes", "--json")
    git(r, "checkout", "-q", "-f", new)
    sgx("index", "--json")
    after = sgx("notes", "--json")
    changed_only = sgx("notes", "--changed", "--json")
    reanchor = sgx("reanchor", "--dry-run", "--json")
    raw = {"refused": refused, "before": accepted.stdout[-20000:], "after": after.stdout[-60000:], "changed": changed_only.stdout[-60000:],
           "reanchor": reanchor.stdout[-60000:] + reanchor.stderr[-2000:]}
    (CTX / "results/b5_raw.json").write_text(json.dumps(raw, indent=1))
    def js(x):
        try:
            return json.loads(x)
        except Exception:
            return None
    after_rows = js(after.stdout) or []
    rean = js(reanchor.stdout) or {}
    moved = {m.get("slug"): m for m in rean.get("moved", [])}
    for i, (k, f, q, where) in enumerate(picked):
        title = f"b5 note {i}: {q}"
        n = next((x for x in after_rows if x.get("title") == title), None)
        state = n.get("freshness") if n else "note not found"
        slug = n.get("slug") if n else None
        mv = moved.get(slug)
        to = mv.get("to") if mv else None
        if k == "unchanged":
            verdict = "correct" if state == "current" else "flagged falsely"
        elif k == "cosmetic":
            verdict = "current (text-only change ignored)" if state == "current" else ("flagged (text changed)" if state == "changed" else "wrong: " + str(state))
        elif k == "body_changed":
            verdict = "correct" if state == "changed" else ("missed change" if state == "current" else "wrong: " + str(state))
        elif k == "moved":
            verdict = ("correct (followed)" if to and where and to.split("#")[-1] == where.split("#")[-1] and to.split("#")[0] == where.split("#")[0]
                       else ("flagged, not followed" if state in ("missing", "changed") else "wrong: " + str(state)))
        else:
            verdict = "correct (orphaned)" if state == "missing" and not to else ("moved to a wrong symbol" if to else "wrong: " + str(state))
        emit("b5.jsonl", bench="B5", arm="sgx", arm_version=a.version(), repo=repo, old=old, new=new, note=i, anchor=f"{f}#{q}",
             truth=k, truth_where=where, sgx_state=state, sgx_reanchor=(mv.get("to") + " (" + mv.get("how", "") + ")") if mv else None,
             verdict=verdict)


if __name__ == "__main__":
    main()
