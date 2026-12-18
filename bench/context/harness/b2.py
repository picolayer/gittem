"""B2 Edges on a Go repository: callers of 30 sampled functions, against gopls call_hierarchy.

  python3 b2.py truth            # sample functions and record gopls' incoming calls (data/b2_truth.json)
  python3 b2.py ARM [ARM ...]    # each arm's callers, scored per function at the level of
                                 # (file, calling function) and of files
Round 3: B2_REPO=<go repo> CTX_ROUND=r3 uses data/r3/b2_<repo>_truth.json, sampled by the same rule.
"""
import json, os, random, re, subprocess, sys
from pathlib import Path

import arms, common, b3_lib
from common import emit, CTX, repos

REPO = os.environ.get("B2_REPO", "caddy")


def truth_path():
    return CTX / "data/b2_truth.json" if REPO == "caddy" else common.data_path(f"b2_{REPO}_truth.json")
SEED = 20261217
N = 30
OTHER_OS = re.compile(r"_(windows|darwin|freebsd|openbsd|netbsd|dragonfly|plan9|solaris|illumos|aix|js|wasm|wasip1|ios|android|bsd)(_\w+)?\.go$")
DECL = re.compile(r"^func (?:\((\w+\s+)?\*?(\w+)(?:\[[^\]]*\])?\)\s+)?(\w+)\s*[\(\[]")


def decls(root):
    out = []
    files = subprocess.run(["git", "-C", str(root), "ls-files", "*.go"], capture_output=True, text=True).stdout.split()
    for f in files:
        if f.endswith("_test.go") or "/testdata/" in f or f.startswith("vendor/") or OTHER_OS.search(f):
            continue
        for i, line in enumerate((Path(root) / f).read_text(errors="ignore").splitlines(), 1):
            m = DECL.match(line)
            if m:
                recv, name = m.group(2), m.group(3)
                out.append({"file": f, "line": i, "col": m.start(3) + 1, "name": name, "recv": recv})
    return out


def enclosing(root, f, line):
    lines = (Path(root) / f).read_text(errors="ignore").splitlines()
    for i in range(min(line, len(lines)) - 1, -1, -1):
        m = DECL.match(lines[i])
        if m:
            return m.group(3)
    return None


def fname(x):
    """The bare function or method name: (*Server).ServeHTTP -> ServeHTTP."""
    return re.split(r"[.)]", x.strip())[-1].strip()


def gopls_callers(root, env, d):
    p = subprocess.run(["gopls", "call_hierarchy", f"{d['file']}:{d['line']}:{d['col']}"], cwd=root, env=env,
                       capture_output=True, text=True, timeout=300)
    out = set()
    for line in p.stdout.splitlines():
        m = re.match(r"caller\[\d+\]: ranges .* from/to function (.+?) in (\S+?):\d+:\d+(?:-\d+)?\s*$", line)
        if m:
            out.add((b3_lib.norm(m.group(2), root), fname(m.group(1))))
    return out, p.returncode, p.stderr[-300:]


def truth():
    root = common.fresh_copy(REPO, "truth", repos()[REPO]["commit"])
    env = common.arm_env("truth")
    ds = decls(root)
    rng = random.Random(SEED)
    rng.shuffle(ds)
    picked = []
    for d in ds:
        if len(picked) >= N:
            break
        callers, rc, err = gopls_callers(root, env, d)
        if rc == 0 and product(callers):
            d["callers"] = sorted(callers)
            picked.append(d)
            print(d["file"], d["recv"], d["name"], len(callers), flush=True)
    truth_path().write_text(json.dumps(picked, indent=1))


# ---- per-arm callers: a set of (file, caller function name) -------------------------------------

def c_plain(a, r, d):
    p = subprocess.run(["rg", "-n", "-w", "-t", "go", d["name"], "."], cwd=r, capture_output=True, text=True)
    out = set()
    for line in p.stdout.splitlines():
        f, ln, _ = line.split(":", 2)
        f = f[2:] if f.startswith("./") else f
        if f == d["file"] and int(ln) == d["line"]:
            continue
        e = enclosing(r, f, int(ln))
        if e and not (f == d["file"] and e == d["name"]):
            out.add((f, e))
    return out


def c_gittem(a, r, d):
    txt, _ = a.mcp.tool("find_references", {"name": d["name"], "path": d["file"], "limit": 1000})
    out, f = set(), None
    body = txt.split("\n\n", 1)[1] if "\n\n" in txt else ""
    for line in body.splitlines():
        if not line.strip():
            continue
        if not line.startswith(" "):
            f = line.strip()
        elif line.startswith("  in "):
            e = line[5:].strip()
            if f and e != "(top level)":
                out.add((f, re.split(r"[.:]+", e)[-1]))
    return out, txt


def c_codegraph(a, r, d):
    p, _ = a.sh(a.cli() + ["callers", d["name"], "-p", str(r), "-f", d["file"], "-l", "500", "-j"])
    out = set()
    try:
        j = json.loads(p.stdout)
        defs = j.get("definitions") or []
        for df in defs:
            for c in df.get("callers", []):
                out.add((c["filePath"], c["name"].split(".")[-1]))
    except Exception:
        pass
    return out


def c_cbm(a, r, d):
    q = (f"MATCH (c)-[:CALLS]->(f) WHERE f.name = '{d['name']}' AND f.file_path = '{d['file']}' "
         f"RETURN c.name, c.file_path")
    out_txt, _ = a.tool("query_graph", {"project": a.project(r), "query": q, "max_rows": 500, "format": "json"})
    out = set()
    try:
        j = json.loads(out_txt)
        for row in j.get("rows", []):
            out.add((row[1], row[0].split(".")[-1]))
    except Exception:
        for line in out_txt.splitlines():
            parts = line.split()
            if len(parts) == 2 and parts[1].endswith(".go"):
                out.add((parts[1], parts[0].split(".")[-1]))
    return out


def c_gortex(a, r, d):
    sym = f"{REPO}/{d['file']}::{(d['recv'] + '.') if d['recv'] else ''}{d['name']}"
    p, _ = a.sh(a.g("call", "relations", "--repo", str(r), "--format", "json", "--arg", "operation=callers",
                    "--arg", "target=" + json.dumps({"symbol": sym}), "--json", json.dumps({"options": {"limit": 500}})))
    out = set()
    try:
        j = json.loads(p.stdout)
        nodes = {n["id"]: n for n in j.get("nodes", [])}
        for e in j.get("edges", []):
            n = nodes.get(e.get("from"))
            if n and n["id"] != sym:
                f = (n.get("file_path") or "").split("/", 1)[-1]
                out.add((f, n.get("name", "").split(".")[-1]))
        if not j.get("edges"):
            for n in j.get("nodes", []):
                if n.get("id") != sym:
                    out.add(((n.get("file_path") or "").split("/", 1)[-1], n.get("name", "").split(".")[-1]))
    except Exception:
        pass
    return out


def c_gitnexus(a, r, d):
    p, _ = a.sh(a.cli() + ["context", d["name"], "-r", Path(r).name, "-f", d["file"], "-l", "500"], cwd=r)
    out = set()
    try:
        j = a._json(p.stdout)
        for c in (j.get("incoming") or {}).get("calls", []):
            out.add((c["filePath"], c["name"].split(".")[-1]))
    except Exception:
        pass
    return out


def c_sgx(a, r, d):
    q = f"{d['file']}#{(d['recv'] + '.') if d['recv'] else ''}{d['name']}"
    p, _ = a.sh(a.cli(r) + ["graph", q, "--json"])
    out = set()
    try:
        j = json.loads(p.stdout)
        nodes = j.get("nodes", {})
        for g in j.get("groups", []):
            if g.get("key") == "callers":
                for nid in g.get("ids", []):
                    m = re.match(r"sym:(.+?)#(.+)", nid)
                    if m:
                        out.add((m.group(1), m.group(2).split(".")[-1]))
    except Exception:
        pass
    return out


def c_graphify(a, r, d):
    name = f"{d['recv']}.{d['name']}" if d["recv"] else d["name"]
    p, _ = a.sh(["graphify", "callers", name], cwd=r)
    if p.returncode == 3 or p.returncode == 4:
        p, _ = a.sh(["graphify", "callers", d["name"]], cwd=r)
    out = set()
    for line in p.stdout.splitlines():
        m = re.match(r"^(\S+\.go):(\d+)", line.strip())
        if m:
            f = b3_lib.norm(m.group(1), r)
            e = enclosing(r, f, int(m.group(2)))
            if e:
                out.add((f, e))
    return out


def c_repowise(a, r, d):
    t = f"{d['file']}::{(d['recv'] + '.') if d['recv'] else ''}{d['name']}"
    p, _ = a.sh(["repowise", "context", t, "--include", "callers", "--format", "json", "--path", str(r)], cwd=r)
    out = set()
    try:
        j = json.loads(p.stdout)
        for tv in j.get("targets", {}).values():
            for c in tv.get("callers", []) or []:
                out.add((c["file"], c["name"].split(".")[-1].split("::")[-1]))
    except Exception:
        pass
    return out


SERENA = {}


def serena_refs(a, r, tasks):
    """One Serena agent (gopls kept warm) answers find_referencing_symbols for every function."""
    req = [[key_of(d), ([d["name"], f"{d['recv']}/{d['name']}", f"({d['recv']}).{d['name']}", f"(*{d['recv']}).{d['name']}"] if d["recv"] else [d["name"]]), d["file"]]
           for d in tasks]
    p, _ = a.sh([a.py(), str(CTX / "harness/serena_driver.py"), str(r), "refs", json.dumps(req)], timeout=7200)
    try:
        SERENA.update(json.loads(p.stdout.strip().splitlines()[-1]))
    except Exception:
        SERENA["__error__"] = (p.stderr or p.stdout)[-500:]


def key_of(d):
    return f"{d['file']}#{(d['recv'] + '.') if d['recv'] else ''}{d['name']}"


def c_serena(a, r, d):
    key = key_of(d)
    res = SERENA.get(key) or {}
    if "out" not in res:
        raise RuntimeError(res.get("error") or SERENA.get("__error__") or "no answer")
    txt = res["out"]
    out = set()
    try:
        data = json.loads(txt)
    except Exception:
        return out, txt

    def walk(x, path=None):
        if isinstance(x, dict):
            path = x.get("relative_path", path)
            np = x.get("name_path") or (x.get("name") if "kind" in x else None)
            if path and np:
                out.add((path, fname(np.split("/")[-1])))
            for k, v in x.items():
                walk(v, k if isinstance(k, str) and k.endswith(".go") else path)
        elif isinstance(x, list):
            for v in x:
                walk(v, path)
    walk(data)
    return out, txt


ADAPT = {"serena": c_serena, "plain": c_plain, "gittem": c_gittem, "codegraph": c_codegraph, "cbm": c_cbm, "gortex": c_gortex,
         "gitnexus": c_gitnexus, "sgx": c_sgx, "graphify": c_graphify, "repowise": c_repowise}


def product(xs):
    return {x for x in xs if not x[0].endswith("_test.go")}


def score(pred, gold):
    pred, gold = product(pred), product(gold)
    tp = len(pred & gold)
    fp_files, gold_files = {f for f, _ in pred}, {f for f, _ in gold}
    return {"pred": len(pred), "gold": len(gold), "tp": tp,
            "precision": tp / len(pred) if pred else None, "recall": tp / len(gold) if gold else None,
            "file_precision": len(fp_files & gold_files) / len(fp_files) if fp_files else None,
            "file_recall": len(fp_files & gold_files) / len(gold_files) if gold_files else None}


def main():
    if sys.argv[1] == "truth":
        return truth()
    tasks = json.loads(truth_path().read_text())[:int(os.environ.get("B2_LIMIT", "1000"))]
    for arm in sys.argv[1:]:
        a = arms.get(arm)
        r = common.fresh_copy(REPO, arm, repos()[REPO]["commit"])
        try:
            a.start(r)
            if arm in ("cbm", "gitnexus"):  # their stores hold one project at a time after B1/B3: (re)index caddy
                if arm == "gitnexus" and REPO != "caddy":
                    # Round 3: B1 on the next repository cleared GitNexus's home registry, and `analyze` skips
                    # a repository whose .gitnexus is current without registering it again: start clean.
                    a.clean(r)
                a.sh(a.index_cmd(r), cwd=r)
            if arm == "serena":
                serena_refs(a, r, tasks)
            for d in tasks:
                gold = {tuple(x) for x in d["callers"]}
                raw = None
                try:
                    res = ADAPT[arm](a, r, d)
                    if isinstance(res, tuple):
                        res, raw = res
                    err = None
                except Exception as e:
                    res, err = set(), repr(e)[:300]
                emit("b2.jsonl", bench="B2", arm=arm, arm_version=a.version(), repo=REPO, commit=repos()[REPO]["commit"],
                     function=f"{d['file']}:{(d['recv'] + '.') if d['recv'] else ''}{d['name']}", error=err,
                     missed=sorted(product(gold) - product(res))[:10], extra=sorted(product(res) - product(gold))[:10], raw=(raw or "")[:300] if not res else None, **score(res, gold))
        finally:
            a.stop()


if __name__ == "__main__":
    main()
