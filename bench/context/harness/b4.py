"""B4 Impact: 20 real pytest commits that change source and tests together. Each arm sees only the
commit's source change (a local commit of just the src/ files on top of the parent, so the changed
tests never leak into the input) and predicts the affected test files. Scored against the test files
the real commit changed: a lower bound of what is affected, so recall is the signal and precision
is understated.

  python3 b4.py commits          # pick the commits (data/b4_commits.json)
  python3 b4.py ARM [ARM ...]
Round 3: B4_REPO=<repo> CTX_ROUND=r3 runs another pytest repository with the same rule; its source
and test layout are in LAYOUT, and its commits in data/r3/b4_<repo>_commits.json.
"""
import json, os, re, subprocess, sys
from pathlib import Path

import arms, common, b3_lib
from common import emit, CTX, repos

REPO = os.environ.get("B4_REPO", "pytest")
# repo: (source prefix, test file rule, folders `stage` may clean). Tests in the package's own
# tests/ folders (scikit-learn, astropy) count as tests, never as source.
LAYOUT = {
    "pytest": ("src/", lambda f: f.startswith("testing/") and Path(f).name.startswith("test_") and f.endswith(".py"), ["src", "testing"]),
    "scikit-learn": ("sklearn/", lambda f: f.startswith("sklearn/") and "/tests/" in f and Path(f).name.startswith("test_") and f.endswith(".py"), ["sklearn"]),
    "astropy": ("astropy/", lambda f: f.startswith("astropy/") and "/tests/" in f and Path(f).name.startswith("test_") and f.endswith(".py"), ["astropy"]),
}


def commits_path():
    return CTX / "data/b4_commits.json" if REPO == "pytest" else common.data_path(f"b4_{REPO}_commits.json")
N = 20
GIT_ID = ["-c", "user.name=ctxbench", "-c", "user.email=ctxbench@localhost"]


def git(r, *a):
    return subprocess.run(["git", "-C", str(r), *a], capture_output=True, text=True).stdout


def is_test(f):
    return LAYOUT[REPO][1](f)


def commits():
    r = common.CTX / "src" / REPO
    head = repos()[REPO]["commit"]
    out = []
    for sha in git(r, "rev-list", "--no-merges", "-n", "600", head).split():
        files = git(r, "diff-tree", "--no-commit-id", "--name-status", "-r", sha).splitlines()
        rows = [l.split("\t") for l in files]
        src = [x[-1] for x in rows if x[-1].startswith(LAYOUT[REPO][0]) and x[-1].endswith(".py") and not is_test(x[-1])
               and "/tests/" not in x[-1] and Path(x[-1]).name != "conftest.py" and x[0][0] == "M"]
        tests = [x[-1] for x in rows if is_test(x[-1])]
        if src and tests and len(src) <= 5 and len(git(r, "rev-list", "--parents", "-n", "1", sha).split()) == 2:
            out.append({"sha": sha, "src": src, "tests": tests, "subject": git(r, "log", "-1", "--format=%s", sha).strip()})
        if len(out) >= N:
            break
    commits_path().write_text(json.dumps(out, indent=1))
    print(len(out), "commits")


def stage(r, c):
    """Working copy at the parent plus only the commit's source change, committed locally."""
    git(r, "checkout", "-q", "-f", c["sha"] + "^")
    git(r, "clean", "-q", "-fd", *LAYOUT[REPO][2])
    git(r, "checkout", c["sha"], "--", *c["src"])
    subprocess.run(["git", *GIT_ID, "-C", str(r), "commit", "-q", "-m", "b4: source change only"], check=True, capture_output=True)


def tests_in(items, r):
    out = []
    for x in items:
        if isinstance(x, dict):
            x = x.get("path") or x.get("file") or x.get("file_path") or x.get("test_file") or x.get("filePath") or ""
        x = b3_lib.norm(str(x).split("::")[0], r)
        # Some tools prefix the repository's folder name; strip it only when that is what it is
        # (astropy's package folder is also called astropy/).
        if x.startswith(REPO + "/") and not (Path(r) / x).exists() and (Path(r) / x[len(REPO) + 1:]).exists():
            x = x[len(REPO) + 1:]
        out.append(x)
    return out


def p_plain(a, r, c):
    out = []
    for f in c["src"]:
        stem = Path(f).stem.lstrip("_")
        out += [t for t in git(r, "ls-files", LAYOUT[REPO][2][-1]).split() if is_test(t) and stem in Path(t).stem]
    return out, None


def p_gittem(a, r, c):
    p, _ = a.sh(["gm", "test", "--affected", "--plan", "--json", "--repo", str(r), "--rev", "HEAD"], cwd=r)
    j = json.loads(p.stdout)
    # "paths" are what it hands pytest: test files, and directories (a conftest.py that uses the
    # changed code stands for its whole directory). A directory selects every test file under it.
    files = [f for f in git(r, "ls-files").split() if is_test(f)]
    out = []
    for x in j.get("paths", []):
        out += [f for f in files if f.startswith(x)] if x.endswith("/") else [x]
    return out, (j.get("selection") or {}).get("full_suite")


def p_codegraph(a, r, c):
    a.update(r)
    p, _ = a.sh(a.cli() + ["affected", "--stdin", "-p", str(r), "-j"], input="\n".join(c["src"]) + "\n")
    j = json.loads(p.stdout)
    return tests_in(j.get("affectedTests", j.get("tests", [])), r), None


def p_gortex(a, r, c):
    a.update(r)
    p, _ = a.sh(["gortex", "affected", "--stdin", "--json"], input="\n".join(str(Path(r) / f) for f in c["src"]) + "\n", cwd=r)
    j = json.loads(p.stdout or "{}")
    return tests_in(j.get("affected_tests") or j.get("tests") or [], r), None  # Go nil slice -> null


def p_cbm(a, r, c):
    a.start()
    a.update(r)
    p, _ = a.sh([a.bin(), "test-impact", "select", "--repo", str(r), "--base", "HEAD~1"], cwd=r)
    try:
        j = json.loads(p.stdout)
    except Exception:
        raise RuntimeError((p.stdout + p.stderr)[-300:])
    found = []

    def walk(x):
        if isinstance(x, str):
            if re.search(r"(^|/)test_[^/]*\.py(::|$)", x):
                found.append(x)
        elif isinstance(x, dict):
            for v in x.values():
                walk(v)
        elif isinstance(x, list):
            for v in x:
                walk(v)
    walk({k: v for k, v in j.items() if k not in ("changed", "changed_files", "diff")} if isinstance(j, dict) else j)
    full = None
    if isinstance(j, dict) and j.get("decision") == "run_all":
        # Its answer is "run everything" (experimental; reasons in run_all_reasons): the whole suite.
        full = "run_all: " + ",".join(j.get("run_all_reasons") or [])
        found = [f for f in git(r, "ls-files").split() if is_test(f)]
    return tests_in(found, r), full


def p_repowise(a, r, c):
    p, _ = a.sh(["repowise", "impacted-tests", "HEAD", "--format", "list", "--path", str(r)], cwd=r)
    ids = [l.strip() for l in p.stdout.splitlines() if l.strip()]
    return tests_in(ids, r), (p.stderr.strip()[-200:] or "all tests") if not ids else None


def p_sgx(a, r, c):
    p, _ = a.sh(a.cli(r) + ["review", "--base", "HEAD~1", "--json"])
    j = json.loads(p.stdout)
    found = []

    def walk(x, key=""):
        if isinstance(x, str):
            if is_test(x.split("#")[0].split(":")[0]):
                found.append(x.split("#")[0].split(":")[0])
        elif isinstance(x, dict):
            for k, v in x.items():
                walk(v, k)
        elif isinstance(x, list):
            for v in x:
                walk(v, key)
    walk(j)
    return tests_in(found, r), None


ADAPT = {"plain": p_plain, "gittem": p_gittem, "codegraph": p_codegraph, "gortex": p_gortex, "cbm": p_cbm,
         "repowise": p_repowise, "sgx": p_sgx}


def main():
    if sys.argv[1] == "commits":
        return commits()
    cs = json.loads(commits_path().read_text())
    for arm in sys.argv[1:]:
        a = arms.get(arm)
        r = common.fresh_copy(REPO, "b4-" + arm) if arm != "plain" else common.fresh_copy(REPO, "b4-plain")
        try:
            if arm == "gortex":
                a.start(r)
            if arm in ("codegraph", "repowise"):  # a first full index; per commit they update
                stage(r, cs[0])
                a.sh(a.index_cmd(r), cwd=r)
            for c in cs:
                stage(r, c)
                if arm in ("repowise",):
                    a.update(r)
                try:
                    pred, full = ADAPT[arm](a, r, c)
                    pred = b3_lib.dedup(pred)
                    err = None
                except Exception as e:
                    pred, full, err = [], None, repr(e)[:300]
                ps, gold = {x for x in pred if is_test(x)}, set(c["tests"])
                suite = sum(1 for f in git(r, "ls-files").split() if is_test(f))
                emit("b4.jsonl", bench="B4", arm=arm, arm_version=a.version(), repo=REPO, commit=c["sha"], src=c["src"], gold=sorted(gold),
                     predicted=len(ps), suite_total=suite, full_suite=full, tp=len(ps & gold), recall=len(ps & gold) / len(gold),
                     precision=(len(ps & gold) / len(ps)) if ps else None, error=err, sample=sorted(ps)[:8])
        finally:
            a.stop()


if __name__ == "__main__":
    main()
