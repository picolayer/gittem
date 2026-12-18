"""Round 3 B3 tasks: larger repositories in four languages, sealed before any arm runs.

Run: uv run --with pyarrow python b3_prep_r3.py <swebench_verified.parquet> <swebench_multilingual.parquet> <out.json>

Rule, fixed before any result was seen:
- Repositories: three SWE-bench Verified repositories not used to tune gittem (scikit-learn,
  matplotlib, astropy), and from SWE-bench Multilingual the largest Go, Rust and TS/JS repositories
  with at least five tasks.
- A task is eligible when its gold patch changes at least one non-test code file of the
  repository's language. Gold = those files.
- Per repository: eligible tasks sorted by sha256(instance_id); the first 10 are taken.
- Split: in that same order, even positions are `sealed`, odd ones `dev`. The sealed half is what
  every arm is reported on; the dev half may be used to tune gittem later.
"""
import hashlib, json, re, sys
import pyarrow.parquet as pq

N = 10
REPOS = {  # SWE-bench repo: (short name, language)
    "scikit-learn/scikit-learn": ("scikit-learn", "python"),
    "matplotlib/matplotlib": ("matplotlib", "python"),
    "astropy/astropy": ("astropy", "python"),
    "prometheus/prometheus": ("prometheus", "go"),
    "gohugoio/hugo": ("hugo", "go"),
    "hashicorp/terraform": ("terraform", "go"),
    "astral-sh/ruff": ("ruff", "rust"),
    "tokio-rs/tokio": ("tokio", "rust"),
    "nushell/nushell": ("nushell", "rust"),
    "babel/babel": ("babel", "ts"),
    "vuejs/core": ("vue-core", "ts"),
    "facebook/docusaurus": ("docusaurus", "ts"),
    "preactjs/preact": ("preact", "js"),
}
EXT = {
    "python": (".py", ".pyi"),
    "go": (".go",),
    "rust": (".rs",),
    "ts": (".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"),
    "js": (".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"),
}


def files_of(patch):
    out = []
    for m in re.finditer(r"^diff --git a/(\S+) b/(\S+)$", patch, re.M):
        if m.group(2) not in out:
            out.append(m.group(2))
    return out


def is_test(p, lang):
    parts = p.split("/")
    name = parts[-1]
    if lang == "python":
        return "tests" in parts or "testing" in parts[:1] or name.startswith("test_") or name.endswith("_test.py") or name == "conftest.py"
    if lang == "go":
        return name.endswith("_test.go") or "testdata" in parts
    if lang == "rust":
        return any(x in parts for x in ("tests", "benches", "fixtures", "test_data", "testdata")) or name in ("tests.rs", "test.rs") or name.endswith(("_tests.rs", "_test.rs"))
    return any(x in parts for x in ("__tests__", "test", "tests", "__fixtures__", "fixtures", "__snapshots__", "e2e")) or bool(re.search(r"\.(test|spec)\.[cm]?[jt]sx?$", name))


def sha(s):
    return hashlib.sha256(s.encode()).hexdigest()


def main(verified, multilingual, dst):
    rows = pq.read_table(verified).to_pylist() + pq.read_table(multilingual).to_pylist()
    picked = []
    for repo, (name, lang) in REPOS.items():
        ok = []
        for r in (x for x in rows if x["repo"] == repo):
            gold = [f for f in files_of(r["patch"]) if f.endswith(EXT[lang]) and not is_test(f, lang)]
            if gold:
                ok.append((r, gold))
        ok.sort(key=lambda x: sha(x[0]["instance_id"]))
        take = ok[:N]
        for i, (r, gold) in enumerate(take):
            picked.append({
                "instance_id": r["instance_id"], "repo": repo, "name": name, "lang": lang,
                "split": "sealed" if i % 2 == 0 else "dev", "base_commit": r["base_commit"],
                "created_at": str(r["created_at"]), "problem_statement": r["problem_statement"],
                "gold_files": gold, "all_patch_files": files_of(r["patch"]),
            })
        print(f"{repo}: {sum(1 for x in rows if x['repo'] == repo)} tasks, {len(ok)} with code gold, {len(take)} taken "
              f"({sum(1 for p in picked if p['repo'] == repo and p['split'] == 'sealed')} sealed)")
    order = list(REPOS)
    picked.sort(key=lambda p: (order.index(p["repo"]), p["created_at"]))
    json.dump(picked, open(dst, "w"), indent=1)
    print(len(picked), "tasks,", sum(p["split"] == "sealed" for p in picked), "sealed")


if __name__ == "__main__":
    main(*sys.argv[1:4])
