#!/usr/bin/env python3
"""Does `gm test --affected` select the tests that fail? Breaks the code of open-source repositories
in one place at a time, runs the whole suite to see which test files fail, and compares them with
the files each gm binary selects for that change. See README.md.

  python3 bench/mutations/run.py setup --work DIR --repo flask
  python3 bench/mutations/run.py run --work DIR --repo flask --gm new=target/debug/gm [--gm old=...]
  python3 bench/mutations/run.py select --work DIR --repo flask --gm new=...   # the same mutations, no suites
  python3 bench/mutations/run.py report --work DIR
"""
import argparse, ast, json, os, platform, random, re, shutil, signal, statistics, subprocess, sys, time
from pathlib import Path

# Folders of nest's integration tests that need no broker or database.
NEST = "auto-mock cookies cors discovery file-upload graceful-shutdown hello-world hooks http-adapters injector lazy-modules " \
       "module-utils nest-application query-method route-conflict scopes security send-files testing-module-override versioning"
REPOS = {
    "flask": {
        "url": "https://github.com/pallets/flask", "commit": "49943b5", "lang": "py", "src": ["src/"],
        "setup": [["uv", "sync", "--frozen", "--group", "tests"]], "data": ["tests/"],
        "suites": [[".venv/bin/python", "-m", "pytest", "-q", "-rfE", "--tb=no", "-p", "no:cacheprovider", "--continue-on-collection-errors", "tests"]],
    },
    "gin": {
        "url": "https://github.com/gin-gonic/gin", "commit": "fb80bbd", "lang": "go", "src": [""],
        "setup": [["go", "mod", "download"]], "data": ["testdata/"], "suites": [["go", "test", "-json", "./..."]],
    },
    "caddy": {
        "url": "https://github.com/caddyserver/caddy", "commit": "5e8b49a", "lang": "go", "src": [""],
        "setup": [["go", "mod", "download"]], "data": ["caddytest/", "modules/"], "suites": [["go", "test", "-json", "-p", "4", "./..."]],
    },
    "nest": {
        "url": "https://github.com/nestjs/nest", "commit": "4f555bf", "lang": "ts", "src": ["packages/"],
        "setup": [["npm", "ci", "--legacy-peer-deps", "--ignore-scripts", "--no-audit", "--no-fund"]], "data": ["integration/", "packages/"],
        "suites": [["node_modules/.bin/vitest", "run", "--reporter=json", "--outputFile={out}"],
                   ["node_modules/.bin/vitest", "run", "--config", "vitest.config.integration.mts", "--fileParallelism", "--reporter=json",
                    "--outputFile={out}", *(f"integration/{d}/" for d in NEST.split())]],
    },
}
# How many mutations that make a test fail to collect, per kind.
KINDS = {"raise": 8, "core": 6, "common": 5, "value": 7, "import": 4, "data": 3}
COMMON = {"get", "set", "run", "new", "add", "create", "open", "close", "init", "load", "register", "call", "build", "handle", "apply",
          "use", "write", "read", "send", "bind", "start", "stop", "parse", "match", "find", "update", "render", "resolve", "with"}
# Services of the machine a suite must not reach: databases, brokers, Docker, other hubs.
PORTS = "1433 1883 2375 2376 2379 3306 4222 5432 5433 5672 6379 6380 6443 7420 7421 7422 8123 9000 9092 11211 15672 27017".split()
TEST = {"py": re.compile(r"(^|/)(test_[^/]*|[^/]*_test|conftest)\.py$|(^|/)tests?/"), "go": re.compile(r"_test\.go$|(^|/)(testdata|caddytest)/"),
        "ts": re.compile(r"\.(spec|test)(-d)?\.[jt]sx?$|(^|/)(tests?|__tests__)/|\.d\.ts$")}
EXT = {"py": ".py", "go": ".go", "ts": ".ts"}


def git(r, *a):
    p = subprocess.run(["git", "-c", "user.name=bench", "-c", "user.email=bench@example.invalid", "-c", "commit.gpgsign=false", "-C", str(r), *a],
                       capture_output=True, text=True)
    if p.returncode:
        sys.exit(f"git {' '.join(a)}: {p.stderr}")
    return p.stdout


def env(work):
    """A home of its own, and package caches in the work folder."""
    home = work / "home"
    home.mkdir(parents=True, exist_ok=True)
    e = {k: v for k, v in os.environ.items() if not k.startswith(("GITTEM", "PYTEST", "DOCKER", "XDG_"))}
    return e | {"HOME": str(home), "GOMODCACHE": str(work / "gomod"), "GOCACHE": str(work / "gocache"), "GOFLAGS": "-mod=readonly", "GOTOOLCHAIN": "local",
                "npm_config_cache": str(work / "npm"), "UV_CACHE_DIR": str(work / "uv"), "PYTHONDONTWRITEBYTECODE": "1", "NO_COLOR": "1",
                "GITTEM_HUB": "http://127.0.0.1:9", "GITTEM_HOME": str(home / "gittem"), "GITTEM_SECRETS_KEYSTORE": "file"}


def boxed(work):
    """On macOS, a sandbox that keeps a suite off the network, the machine's services and other folders."""
    if platform.system() != "Darwin":
        print("no sandbox on this system: run this in a container or VM without services", file=sys.stderr)
        return []
    deny = " ".join(f'(remote ip "localhost:{p}")' for p in PORTS)
    temp = '(subpath "/private/var/folders")'
    f = work / "box.sb"
    f.write_text(f"""(version 1)(allow default)(deny file-write*)(allow file-write* (subpath "{work}") {temp} (subpath "/dev"))
(deny network-outbound)(allow network-outbound (remote ip "localhost:*") (remote unix-socket (subpath "{work}")) (remote unix-socket {temp}))
(deny network-outbound {deny})""")
    return ["sandbox-exec", "-f", str(f)]


def tracked(r):
    return git(r, "ls-files").splitlines()


def is_test(cfg, f):
    return bool(re.search({"py": r"^tests/.*test_[^/]*\.py$", "go": r"_test\.go$", "ts": r"^(packages|integration)/.*\.spec\.ts$"}[cfg["lang"]], f))


def suite(cfg, r, work, timeout=900):
    """The failing test files (Go: every test file of a failing package), or None when it took too long."""
    files, failed = [f for f in tracked(r) if is_test(cfg, f)], set()
    for i, cmd in enumerate(cfg["suites"]):
        out = work / f"out-{r.name}-{i}.json"
        out.unlink(missing_ok=True)
        p = subprocess.Popen([*boxed(work), *(c.replace("{out}", str(out)) for c in cmd)], cwd=r, env=env(work), stdin=subprocess.DEVNULL,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace", start_new_session=True)
        try:
            text, _ = p.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)
            p.wait()
            return None
        if cfg["lang"] == "py":
            failed |= set(re.findall(r"^(?:FAILED|ERROR) ([^\s:]+\.py)", text, re.M))
            if p.returncode and not failed:  # conftest.py itself doesn't load
                failed |= set(files)
        elif cfg["lang"] == "go":
            module = re.search(r"^module (\S+)", (r / "go.mod").read_text(), re.M)[1]
            for l in text.splitlines():
                e = json.loads(l) if l.startswith("{") else {}
                if e.get("Action") == "fail" and e.get("Package", "").startswith(module):
                    d = e["Package"][len(module):].strip("/")
                    failed |= {f for f in files if str(Path(f).parent) == (d or ".")}
        elif not out.exists():
            sys.exit(f"no report from {cmd[0]}:\n{text[-3000:]}")
        else:
            failed |= {os.path.relpath(x["name"], r.resolve()) for x in json.loads(out.read_text())["testResults"] if x["status"] == "failed"}
    return failed


def ran(cfg, r):
    """The test files the suites run."""
    only = [c.rstrip("/") + "/" for c in cfg["suites"][-1] if c.startswith("integration/")]
    return {f for f in tracked(r) if is_test(cfg, f) and (not f.startswith("integration/") or f.startswith(tuple(only or [""])))}


def selected(gm, cfg, r, work):
    p = subprocess.run([gm, "test", "--affected", "--plan", "--json", "--repo", str(r), "--rev", "HEAD"], cwd=r, env=env(work), capture_output=True, text=True)
    try:
        j = json.loads(p.stdout)
    except ValueError:
        sys.exit(f"{gm}: {p.stdout[-500:]}{p.stderr[-1500:]}")
    every, s = ran(cfg, r), j.get("selection") or {}
    if s.get("full_suite"):
        return every, True, [], 0, 0
    got = set()
    for x in j.get("paths", []):
        got |= {f for f in every if f.startswith(x)} if x.endswith("/") else {x}
    for dirs in re.findall(r"go test ([^&|;]+)", json.dumps(j.get("plan"))):
        for d in re.findall(r"\./[^\s'\"\\]*|(?<=\s)\.(?=\s|$)", " " + dirs):
            d = d.removeprefix("./") or "."
            got |= {f for f in every if (f.startswith(d[:-3]) if d.endswith("...") else str(Path(f).parent) == d)}
    return got & every, False, j.get("unfollowed") or [], (j.get("further") or {}).get("tests", 0), j.get("loaded", 0)


# ---- mutations: (path, line, what, new text) ----

def functions(lang, text):
    """(name, line index where the body starts, line index after its end, indentation) per function."""
    lines, out = text.splitlines(), []
    if lang == "py":
        for n in ast.walk(ast.parse(text)):
            if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef)):
                doc = isinstance(n.body[0], ast.Expr) and isinstance(getattr(n.body[0], "value", None), ast.Constant)
                first = n.body[1] if doc and len(n.body) > 1 else n.body[0]
                if first.lineno > n.lineno and not (doc and len(n.body) == 1):
                    out.append((n.name, first.lineno - 1, n.end_lineno, " " * first.col_offset))
        return out
    for i, l in enumerate(lines):
        if not l.rstrip().endswith("{"):
            continue
        ind = l[: len(l) - len(l.lstrip())]
        # The head may take several lines: back to the one with the same indentation that opens it.
        j = i
        while j > 0 and i - j < 15 and re.match(r"\s*[)}]", lines[j]):
            j -= 1
            while j > 0 and i - j < 15 and not (lines[j].startswith(ind) and lines[j][len(ind):][:1].strip()):
                j -= 1
        head = " ".join(lines[j : i + 1])
        m = re.match(r"func (?:\([^)]*\) )?(\w+)", head) if lang == "go" else re.match(
            r"\s*(?:export |default |public |private |protected |static |override |async )*(?:function )?(#?\w+)(?:<[^(]*>)?\(.*\)(?:: [^=]+)? \{$", head)
        if not m or m[1] in ("if", "for", "while", "switch", "catch", "function", "return", "describe", "it") or lang == "go" and ind:
            continue
        end = next((k for k in range(i + 1, len(lines)) if lines[k].startswith(ind + "}")), None)
        if end and end > i + 1:
            out.append((m[1], i + 1, end, ind + ("\t" if lang == "go" else "  ")))
    return out


def broken(lang, lines, f):
    name, a, _, ind = f
    stop = {"py": 'raise RuntimeError("mutated")', "go": 'panic("mutated")', "ts": "throw new Error('mutated');"}[lang]
    return [*lines[:a], ind + stop, *lines[a:]], a + 1, f"{name} raises"


def wrong_value(lang, lines, f, rng):
    """Another result, still of the right type where the language checks it."""
    name, a, b, _ = f
    rules = [(r" == ", " != "), (r" != ", " == "), (r"\btrue\b", "false"), (r"\bfalse\b", "true"), (r" === ", " !== "), (r" !== ", " === ")]
    if lang == "py":
        rules = [(r"^(\s*)return (?!None\b)[^\[({]+$", r"\1return None"), *rules[:2], (r"\bTrue\b", "False"), (r"\bFalse\b", "True"), (r" is not None", " is None")]
    elif lang == "ts":
        rules.append((r"^(\s*)return [^;]+;$", r"\1return undefined as any;"))
    found = [(k, p, s) for k in range(a, b) for p, s in rules if not re.match(r"\s*(//|\*|#)", lines[k]) and re.search(p, lines[k])]
    if not found:
        return None
    k, p, s = rng.choice(found)
    return [*lines[:k], re.sub(p, s, lines[k], count=1), *lines[k + 1 :]], k + 1, f"{name}: {lines[k].strip()[:60]} → {re.sub(p, s, lines[k], count=1).strip()[:40]}"


def swapped(lang, lines, rng):
    """`from .a import x, y` → `from .a import y as x, x as y`."""
    rule = {"py": r"^from (\S+) import (\w+)$", "ts": r"^import \{ (\w+(?:, \w+)+) \} from (.*)$"}.get(lang)
    found = [(k, m) for k, l in enumerate(lines) if rule and (m := re.match(rule, l))]
    if lang == "py":  # one name per line: two of one module, one for the other
        found = [(k, m, o) for k, m in found for n, o in found if o[1] == m[1] and o[2] != m[2] and m[1].startswith(".")]
        if not found:
            return None
        k, m, o = rng.choice(found)
        return [*lines[:k], f"from {m[1]} import {o[2]} as {m[2]}", *lines[k + 1 :]], k + 1, f"import {o[2]} as {m[2]}"
    found = [(k, m) for k, m in found if "'." in m[2] and "interface" not in m[2]]
    if not found:
        return None
    k, m = rng.choice(found)
    a, b, *rest = m[1].split(", ")
    return [*lines[:k], f"import {{ {', '.join([f'{b} as {a}', f'{a} as {b}', *rest])} }} from {m[2]}", *lines[k + 1 :]], k + 1, f"swaps the imports {a} and {b}"


def candidates(cfg, r, kind, rng):
    """Endless, in an order the seed decides: a file, then a place in it, so that no large file dominates."""
    lang, files = cfg["lang"], tracked(r)
    src = [f for f in files if f.endswith(EXT[lang]) and f.startswith(tuple(cfg["src"])) and not TEST[lang].search(f) and "/example" not in "/" + f]
    if kind == "data":
        code = (".py", ".go", ".ts", ".js", ".mjs", ".mts", ".md", ".rst", ".toml", ".lock", ".mod", ".sum", ".snap", ".png", ".ico")
        src = [f for f in files if f.startswith(tuple(cfg["data"])) and not f.endswith(code) and not Path(f).name.startswith((".", "LICENSE", "package.json", "tsconfig"))
               and (r / f).stat().st_size]
        rng.shuffle(src)
        for f in src:
            yield f, 1, "emptied", ""
        return
    if kind == "core":  # the files most others import
        stems = {}
        for f in src:
            for s in set(re.findall(r"[./]([\w-]+)(?:\.js)?['\"]" if lang == "ts" else r"^\s*from \.+([\w.]+) import" if lang == "py" else r'/([\w]+)"', (r / f).read_text(), re.M)):
                stems[s] = stems.get(s, 0) + 1
        key = (lambda f: Path(f).parent.name) if lang == "go" else (lambda f: Path(f).stem)
        src = sorted([f for f in src if functions(lang, (r / f).read_text())], key=lambda f: (-stems.get(key(f), 0), f))[:25]
    seen, misses = set(), 0
    while src and misses < 400:
        misses += 1
        f = rng.choice(src)
        text = (r / f).read_text()
        lines, fs = text.splitlines(), functions(lang, text)
        if kind == "common":
            fs = [x for x in fs if x[0].lower() in COMMON]
        if kind == "import":
            m = swapped(lang, lines, rng)
        elif not fs:
            continue
        elif kind == "value" or kind == "core" and rng.random() < 0.4:
            m = wrong_value(lang, lines, rng.choice(fs), rng)
        else:
            m = broken(lang, lines, rng.choice(fs))
        if m and (f, m[1], m[2]) not in seen:
            seen.add((f, m[1], m[2]))
            misses = 0
            yield f, m[1], m[2], "\n".join(m[0]) + "\n"


def measure(cfg, r, work, gms, base, rec):
    """Commits the mutation, asks each gm, and goes back."""
    git(r, "commit", "-qam", "mutated")
    try:
        for name, gm in gms.items():
            got, full, unfollowed, further, loaded = selected(gm, cfg, r, work)
            rec["arms"][name] = {"selected": len(got), "full": full, "missed": sorted(set(rec["failed"]) - got), "unfollowed": unfollowed, "further": further, "loaded": loaded}
    finally:
        git(r, "reset", "-q", "--hard", base)


def run(a, cfg, r, work, gms):
    base = git(r, "rev-parse", "HEAD").strip()
    flaky = set()
    for _ in range(2):
        flaky |= suite(cfg, r, work) or set()
    print(f"{a.repo}: {len(ran(cfg, r))} test files, {len(flaky)} fail without a mutation: {sorted(flaky)[:5]}", flush=True)
    path = work / f"{a.repo}.jsonl"
    old = [json.loads(l) for l in path.read_text().splitlines()] if path.exists() else []
    tried = {(x["kind"], x["path"], x["what"], x["line"]): x for x in old}
    with path.open("a") as log:
        for kind, want in KINDS.items():
            want, rng, got, tries = round(want * a.scale), random.Random(f"{a.seed}-{a.repo}-{kind}"), 0, 0
            for f, line, what, text in candidates(cfg, r, kind, rng):
                if got >= want or tries >= want * 4:
                    break
                tries += 1
                if (x := tried.get((kind, f, what, line))) is not None:
                    got += bool(x["failed"])
                    continue
                (r / f).write_text(text)
                t = time.time()
                failed = suite(cfg, r, work)
                rec = {"repo": a.repo, "kind": kind, "path": f, "line": line, "what": what, "failed": sorted((failed or set()) - flaky), "timeout": failed is None, "arms": {}}
                if rec["failed"]:
                    got += 1
                    measure(cfg, r, work, gms, base, rec)
                git(r, "reset", "-q", "--hard", base)
                git(r, "clean", "-qfd")
                log.write(json.dumps(rec) + "\n")
                log.flush()
                arms = " ".join(f"{n} {len(rec['failed']) - len(x['missed'])}/{len(rec['failed'])} of {x['selected']}" for n, x in rec["arms"].items())
                print(f"{kind:7}{f}:{line} {what[:70]} | {'too slow' if rec['timeout'] else arms or 'no test fails'} | {time.time() - t:.0f} s", flush=True)


def select(a, cfg, r, work, gms):
    """The recorded mutations again, for another build: only what it selects."""
    base, path = git(r, "rev-parse", "HEAD").strip(), work / f"{a.repo}.jsonl"
    recs = [json.loads(l) for l in path.read_text().splitlines()]
    wanted = {(x["kind"], x["path"], x["what"], x["line"]): x for x in recs if x["failed"]}
    for kind in KINDS:
        left = sum(k[0] == kind for k in wanted)
        for f, line, what, text in candidates(cfg, r, kind, random.Random(f"{a.seed}-{a.repo}-{kind}")) if left else ():
            if x := wanted.pop((kind, f, what, line), None):
                (r / f).write_text(text)
                measure(cfg, r, work, gms, base, x)
                left -= 1
            if not left:
                break
    path.write_text("".join(json.dumps(x) + "\n" for x in recs))


def report(work):
    print("| Repository | Mutations that fail a test | gm | Failing test files selected | Mutations with a miss | Selected files, median | Whole suite |\n|---|---|---|---|---|---|---|")
    misses = []
    for path in sorted(work.glob("*.jsonl")):
        recs = [x for x in map(json.loads, path.read_text().splitlines()) if x["failed"]]
        for arm in recs[0]["arms"] if recs else ():
            xs = [x["arms"][arm] for x in recs]
            failing, missed = sum(len(x["failed"]) for x in recs), sum(len(x["missed"]) for x in xs)
            print(f"| {path.stem} | {len(recs)} | {arm} | {failing - missed} of {failing} ({1 - missed / failing:.3f}) | {sum(bool(x['missed']) for x in xs)} "
                  f"| {statistics.median(x['selected'] for x in xs):g} | {sum(x['full'] for x in xs)} |")
            misses += [f"{arm} {x['repo']} {x['kind']} {x['path']}:{x['line']} {x['what']}: {len(x['arms'][arm]['missed'])} of {len(x['failed'])} "
                       f"missed, {x['arms'][arm]['selected']} selected{', said it can’t tell' if x['arms'][arm]['unfollowed'] else ''}{', said more are further away' if x['arms'][arm].get('further') else ', said more load it' if x['arms'][arm].get('loaded') else ''}: "
                       f"{', '.join(x['arms'][arm]['missed'][:4])}" for x in recs if x["arms"][arm]["missed"]]
    print("\n" + "\n".join(misses))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("do", choices=["setup", "run", "select", "report"])
    p.add_argument("--work", type=Path, required=True, help="folder for clones, caches and results")
    p.add_argument("--repo", choices=REPOS)
    p.add_argument("--gm", action="append", default=[], metavar="NAME=PATH")
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--scale", type=float, default=1, help="1: about 33 mutations a repository")
    a = p.parse_args()
    work = a.work.resolve()
    if a.do == "report":
        return report(work)
    cfg, r = REPOS[a.repo], work / "src" / a.repo
    if a.do == "setup":
        if not r.exists():
            subprocess.run(["git", "clone", "-q", cfg["url"], str(r)], check=True)
            git(r, "checkout", "-q", cfg["commit"])
        for cmd in cfg["setup"]:
            subprocess.run(cmd, cwd=r, env=env(work), check=True)
        return
    gms = {n: str(Path(g).resolve()) for n, g in (x.split("=", 1) for x in a.gm)}
    (run if a.do == "run" else select)(a, cfg, r, work, gms)


if __name__ == "__main__":
    main()
