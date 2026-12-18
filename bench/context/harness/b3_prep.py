"""B3 task selection from SWE-bench Verified (princeton-nlp/SWE-bench_Verified, test split).

Run: uv run --with pyarrow python b3_prep.py <parquet> <out.json>
Picks tasks with a fixed seed, sealed before any arm runs. Gold = non-test code files the gold
patch changes (the `patch` field is already the non-test part of the fix; documentation files such
as docs/releases/*.txt are left out because no arm indexes them as code).
"""
import json, random, re, sys
import pyarrow.parquet as pq

SEED = 20261217
PLAN = {"django/django": 20, "pytest-dev/pytest": 10}
CODE_EXT = (".py", ".pyi")


def files_of(patch):
    out = []
    for m in re.finditer(r"^diff --git a/(\S+) b/(\S+)$", patch, re.M):
        if m.group(2) not in out:
            out.append(m.group(2))
    return out


def is_test(p):
    parts = p.split("/")
    name = parts[-1]
    return "tests" in parts or "testing" in parts[:1] or name.startswith("test_") or name.endswith("_test.py") or name == "conftest.py"


def main(src, dst):
    t = pq.read_table(src).to_pylist()
    rng = random.Random(SEED)
    picked = []
    for repo, n in PLAN.items():
        rows = [r for r in t if r["repo"] == repo]
        rows.sort(key=lambda r: r["instance_id"])
        ok = []
        for r in rows:
            gold = [f for f in files_of(r["patch"]) if f.endswith(CODE_EXT) and not is_test(f)]
            if gold:
                ok.append((r, gold))
        for r, gold in sorted(rng.sample(ok, n), key=lambda x: x[0]["created_at"]):
            picked.append({
                "instance_id": r["instance_id"], "repo": repo, "base_commit": r["base_commit"],
                "created_at": str(r["created_at"]), "problem_statement": r["problem_statement"],
                "gold_files": gold, "all_patch_files": files_of(r["patch"]),
            })
        print(repo, len(rows), "tasks,", len(ok), "with code gold,", n, "picked")
    json.dump(picked, open(dst, "w"), indent=1)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
