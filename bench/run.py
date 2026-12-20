#!/usr/bin/env python3
"""gittem workflow benchmarks: realistic user stories, baseline git/CI process vs gittem.

Python 3 standard library only. See bench/README.md for methodology and caveats, and
bench/stories.md for the full story list (including the ones not measurable yet).

    python3 bench/run.py                       # all measurable stories on this repo
    python3 bench/run.py --story remote-test-rust --reps 5
    python3 bench/run.py --repo ~/src/app      # another repo (copied, never modified)
    python3 bench/run.py --repo fixture        # synthetic Rust workspace, no external deps
    python3 bench/run.py --quick               # fewer reps, smaller synthetic monorepo

Everything happens in a temporary directory: a copy of the target repo, a bare git remote
standing in for GitHub, a CI workspace, and an isolated gittem hub + nodes (GITTEM_HOME points
into the temp dir). Only processes this script starts are stopped.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import math
import os
import platform
import random
import re
import resource
import shlex
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKIP_DIRS = {"node_modules", "target", "dist", "build", ".git", "vendor", "__pycache__", ".venv", "venv"}
TIME_BIN = "/usr/bin/time" if Path("/usr/bin/time").exists() else None

STORIES = {
    # id: (title, story ids in stories.md)
    "remote-test-rust": ("Run the Rust test suite on another machine after a small change", ["S01", "S03", "S04", "S23"]),
    "remote-test-ts": ("Type-check the web app on another machine after a small change", ["S02"]),
    "code-sync": ("Second machine gets the code, then a one-line change", ["S03", "S08"]),
    "snapshot-scale": ("Large (synthetic) monorepo: first sync and a one-file change", ["S13"]),
    "symbol-lookup": ("Agent: where is X defined and what calls it (10 symbols)", ["S05"]),
    "orientation": ("Agent: get oriented in the repo", ["S06"]),
    "dispatch": ("Agent runs a quick command on another machine (fixed overhead)", ["S07"]),
    "index": ("Code index: cold start, reindex after a change, query latency", ["S14"]),
    "agent-rules": ("Agent reads the team's rules (all instruction files vs unified view)", ["S11"]),
}
DEFAULT_ORDER = list(STORIES)


# ----------------------------------------------------------------------------- utilities

def log(msg: str) -> None:
    print(f"[bench {time.strftime('%H:%M:%S')}] {msg}", flush=True)


def stats(xs: list[float]) -> dict:
    xs = sorted(x for x in xs if x is not None)
    if not xs:
        return {"n": 0}
    p90 = xs[min(len(xs) - 1, max(0, math.ceil(0.9 * len(xs)) - 1))]  # nearest rank
    return {"n": len(xs), "median": statistics.median(xs), "p90": p90, "min": xs[0], "max": xs[-1]}


def child_cpu() -> float:
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return r.ru_utime + r.ru_stime


def run(cmd: str, cwd: Path | None = None, env: dict | None = None, check: bool = True, quiet: bool = True) -> dict:
    """Run a shell command; return wall time, child CPU time, exit code and output."""
    c0, t0 = child_cpu(), time.perf_counter()
    p = subprocess.run(cmd, shell=True, cwd=cwd, env=env, capture_output=True, text=True, errors="replace",
                       stdin=subprocess.DEVNULL)
    wall, cpu = time.perf_counter() - t0, child_cpu() - c0
    if check and p.returncode != 0:
        raise RuntimeError(f"command failed ({p.returncode}): {cmd}\n{p.stdout[-2000:]}\n{p.stderr[-2000:]}")
    if not quiet:
        sys.stdout.write(p.stdout)
    return {"wall": wall, "cpu": cpu, "code": p.returncode, "out": p.stdout, "err": p.stderr}


def timed_cmd(cmd: str) -> str:
    """Wrap a command so its own CPU time shows up in its output (same wrapper in every variant)."""
    inner = f"sh -c {shlex.quote(cmd)}"
    return f"{TIME_BIN} -p {inner}" if TIME_BIN else inner


def parse_time_output(text: str) -> float | None:
    user = re.findall(r"^user\s+([\d.]+)\s*$", text, re.M)
    sys_ = re.findall(r"^sys\s+([\d.]+)\s*$", text, re.M)
    if user and sys_:
        return float(user[-1]) + float(sys_[-1])
    return None


def proc_cpu(pid: int) -> float:
    """Cumulative CPU seconds of a running process (ps), 0 if unknown."""
    try:
        out = subprocess.run(["ps", "-o", "time=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    except OSError:
        return 0.0
    if not out:
        return 0.0
    secs = 0.0
    days = 0
    if "-" in out:
        d, out = out.split("-", 1)
        days = int(d)
    for part in out.split(":"):
        secs = secs * 60 + float(part)
    return secs + days * 86400


def dir_bytes(p: Path) -> int:
    total = 0
    for dirpath, _, files in os.walk(p):
        for f in files:
            try:
                total += os.lstat(os.path.join(dirpath, f)).st_size
            except OSError:
                pass
    return total


def free_port(start: int) -> int:
    for port in range(start, start + 200):
        with socket.socket() as s:
            try:
                s.bind(("127.0.0.1", port))
                return port
            except OSError:
                continue
    raise RuntimeError("no free port")


def git_env() -> dict:
    e = dict(os.environ)
    e.update({
        "GIT_AUTHOR_NAME": "bench", "GIT_AUTHOR_EMAIL": "bench@example.invalid",
        "GIT_COMMITTER_NAME": "bench", "GIT_COMMITTER_EMAIL": "bench@example.invalid",
        "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0",
    })
    e.pop("GIT_DIR", None)
    return e


# ----------------------------------------------------------------------------- hub client

class Hub:
    def __init__(self, gm: Path, home: Path, repo: Path, port: int, logs: Path):
        self.gm, self.home, self.repo, self.port, self.logs = gm, home, repo, port, logs
        self.url = f"http://127.0.0.1:{port}"
        self.token = "gt_bench_" + "".join(random.choice("0123456789abcdef") for _ in range(24))
        self.env = dict(os.environ, GITTEM_HOME=str(home), RUST_LOG="warn")
        self.env.pop("GITTEM_TOKEN", None)
        self.procs: dict[str, subprocess.Popen] = {}
        self.node_ids: dict[str, str] = {}

    def start(self) -> float:
        t0 = time.time()
        f = open(self.logs / "hub.log", "w")
        self.procs["hub"] = subprocess.Popen(
            [str(self.gm), "hub", "--listen", f"127.0.0.1:{self.port}", "--repo", str(self.repo),
             "--token", self.token, "--name", "bench hub"],
            env=self.env, stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        self.wait(lambda: self.get("/hub"), 30, "hub to listen")
        self.wait(lambda: self.get("/code/summary"), 300, "code index")
        return time.time() - t0

    def wait(self, fn, timeout: float, what: str):
        deadline = time.time() + timeout
        last = None
        while time.time() < deadline:
            try:
                v = fn()
                if v:
                    return v
            except Exception as e:  # noqa: BLE001 - polling
                last = e
            for p in self.procs.values():
                if p.poll() is not None and p is self.procs.get("hub"):
                    raise RuntimeError(f"hub exited while waiting for {what}; see {self.logs / 'hub.log'}")
            time.sleep(0.02)
        raise TimeoutError(f"timed out waiting for {what}: {last}")

    def request(self, method: str, path: str, body=None, raw: bool = False):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(self.url + "/api" + path, data=data, method=method)
        req.add_header("Authorization", f"Bearer {self.token}")
        if data is not None:
            req.add_header("Content-Type", "application/json")
        with urllib.request.urlopen(req, timeout=600) as r:
            b = r.read()
        return b if raw else json.loads(b)

    def get(self, path: str, raw: bool = False):
        return self.request("GET", path, raw=raw)

    def post(self, path: str, body):
        return self.request("POST", path, body)

    def start_node(self, name: str, workdir: Path | None = None) -> str:
        if name in self.node_ids and self.procs[f"node:{name}"].poll() is None:
            return self.node_ids[name]
        args = [str(self.gm), "node", "--hub", self.url, "--token", self.token, "--name", name, "--kind", "desktop"]
        if workdir:
            args += ["--workdir", str(workdir)]
        f = open(self.logs / f"node-{name}.log", "w")
        self.procs[f"node:{name}"] = subprocess.Popen(args, env=self.env, stdout=f, stderr=subprocess.STDOUT,
                                                      stdin=subprocess.DEVNULL)

        def online():
            for n in self.get("/nodes"):
                if n["name"] == name and n["status"] == "online":
                    return n["id"]
            return None
        self.node_ids[name] = self.wait(online, 30, f"node {name}")
        return self.node_ids[name]

    def stop_node(self, name: str):
        p = self.procs.pop(f"node:{name}", None)
        if p:
            p.terminate()
            try:
                p.wait(5)
            except subprocess.TimeoutExpired:
                p.kill()
        self.node_ids.pop(name, None)

    def node_pid(self, name: str) -> int:
        return self.procs[f"node:{name}"].pid

    def run_job(self, command: str, node: str, sync: bool | None = None, project: str | None = None,
                poll: float = 0.02, timeout: float = 1800) -> dict:
        """POST a job and poll it to completion. Timings use hub timestamps (same clock, ms)."""
        body = {"command": command, "node": node}
        if sync is not None:
            body["sync"] = sync
        if project:
            body["project"] = project
        t0 = time.time()
        job = self.post("/jobs", body)
        jid = job["id"]
        deadline = t0 + timeout
        while True:
            v = self.get(f"/jobs/{jid}")
            if v["job"]["status"] in ("succeeded", "failed", "cancelled"):
                break
            if time.time() > deadline:
                self.post(f"/jobs/{jid}/cancel", {})
                raise TimeoutError(f"job {jid} timed out")
            time.sleep(poll)
        t_seen = time.time()
        j, logs = v["job"], v["logs"]
        snap = next((l for l in logs if l["stream"] == "system" and l["text"].startswith("snapshot ready")), None)
        first_out = next((l for l in logs if l["stream"] in ("stdout", "stderr")), None)
        snap_mb = None
        if snap:
            m = re.search(r"\(([\d.]+) (KB|MB)[,)]", snap["text"])
            snap_mb = (float(m.group(1)) / (1000 if m.group(2) == "KB" else 1)) if m else None
        text = "\n".join(l["text"] for l in logs if l["stream"] in ("stdout", "stderr"))
        started = j["started_at"] / 1000 if j["started_at"] else None
        finished = j["finished_at"] / 1000 if j["finished_at"] else t_seen
        cmd_start = (snap["ts"] / 1000) if snap else started
        return {
            "id": jid, "status": j["status"], "exit_code": j["exit_code"], "sync": j["sync"],
            "total": finished - t0,                                   # POST -> finished (time to green)
            "observed": t_seen - t0,                                  # incl. our polling delay
            "dispatch": (started - t0) if started else None,          # POST -> node says started
            "sync_s": (snap["ts"] / 1000 - started) if (snap and started) else 0.0,
            "run": (finished - cmd_start) if cmd_start else None,     # command itself
            "first_output": (first_out["ts"] / 1000 - t0) if first_out else None,
            "snapshot_mb": snap_mb,
            "cmd_cpu": parse_time_output(text),
            "tail": text[-1500:],
        }

    def snapshot_bytes(self, project: str | None = None) -> int:
        """Exact size of the snapshot a sync job downloads (job logs only say it to 0.1 MB)."""
        q = f"?project={project}" if project else ""
        return len(self.get(f"/repo/snapshot{q}", raw=True))

    def stop(self):
        for k in list(self.procs):
            p = self.procs.pop(k)
            p.terminate()
        time.sleep(0.2)
        for p in list(self.procs.values()):
            if p.poll() is None:
                p.kill()


class Mcp:
    """Minimal MCP stdio client for `gm mcp` (newline-delimited JSON-RPC)."""

    def __init__(self, hub: Hub):
        self.p = subprocess.Popen([str(hub.gm), "mcp", "--hub", hub.url, "--token", hub.token], env=hub.env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        self.n = 0
        self.call_raw("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bench", "version": "0"}})

    def call_raw(self, method: str, params: dict) -> tuple[dict, str, float]:
        self.n += 1
        t0 = time.perf_counter()
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        line = self.p.stdout.readline()
        return json.loads(line), line, time.perf_counter() - t0

    def tool(self, name: str, args: dict) -> tuple[str, float, bool]:
        """Returns (text the agent sees, latency s, is_error). The text can be JSON followed by
        notes, such as what the index may be missing: read the JSON with `answer`."""
        resp, _, lat = self.call_raw("tools/call", {"name": name, "arguments": args})
        res = resp.get("result", {})
        text = "".join(c.get("text", "") for c in res.get("content", []))
        return text, lat, bool(res.get("isError"))

    def close(self):
        try:
            self.p.stdin.close()
            self.p.wait(5)
        except Exception:  # noqa: BLE001
            self.p.kill()


# ----------------------------------------------------------------------------- workspace setup

def list_repo_files(repo: Path) -> list[str]:
    try:
        out = subprocess.run(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], cwd=repo,
                             capture_output=True, check=True).stdout
        files = [f for f in out.decode().split("\0") if f]
        if files:
            return [f for f in files if not (set(Path(f).parts) & SKIP_DIRS) and (repo / f).is_file()]
    except (subprocess.CalledProcessError, FileNotFoundError):
        pass
    files = []
    for dirpath, dirs, fs in os.walk(repo):
        dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
        for f in fs:
            files.append(os.path.relpath(os.path.join(dirpath, f), repo))
    return files


def make_rust_fixture(dst: Path, crates=("base", "net", "store", "app"), modules=12, fns=12):
    """Synthetic Rust workspace without external deps: a core crate and dependents, with tests."""
    (dst / "crates").mkdir(parents=True)
    (dst / "Cargo.toml").write_text('[workspace]\nmembers = [%s]\nresolver = "2"\n' % ", ".join(f'"crates/{c}"' for c in crates))
    (dst / ".gitignore").write_text("/target\n")
    (dst / "README.md").write_text("# bench fixture\n\nSynthetic Rust workspace generated by bench/run.py.\n")
    for ci, c in enumerate(crates):
        d = dst / "crates" / c
        (d / "src").mkdir(parents=True)
        deps = "" if c == "base" else '\n[dependencies]\nbase = { path = "../base" }\n'
        (d / "Cargo.toml").write_text(f'[package]\nname = "{c}"\nversion = "0.1.0"\nedition = "2021"\n{deps}')
        lib = [f"pub mod m{m};" for m in range(modules)]
        (d / "src" / "lib.rs").write_text("\n".join(lib) + "\n")
        for m in range(modules):
            body = []
            for f in range(fns):
                call = f"base::m{m}::base_f{f}(x)" if c != "base" else f"x.wrapping_mul({f + 3})"
                body.append(f"pub fn {c}_f{f}(x: u64) -> u64 {{ {call} ^ {ci * 1000 + m * 10 + f} }}")
            body.append("#[cfg(test)]\nmod tests {\n    use super::*;")
            for f in range(0, fns, 3):
                body.append(f"    #[test]\n    fn t{f}() {{ assert_eq!({c}_f{f}(0), {c}_f{f}(0)); }}")
            body.append("}")
            (d / "src" / f"m{m}.rs").write_text("\n".join(body) + "\n")


def make_big_tree(dst: Path, files: int, kb: int):
    """Synthetic large source tree (Rust-looking files) for scale tests."""
    rnd = random.Random(42)
    words = ["alpha", "beta", "gamma", "delta", "omega", "sensor", "motor", "frame", "packet", "buffer", "state", "config"]
    per_dir = 200
    for i in range(files):
        d = dst / "src" / f"pkg{i // per_dir:03d}"
        d.mkdir(parents=True, exist_ok=True)
        lines, size, n = [], 0, 0
        while size < kb * 1024:
            a, b = rnd.choice(words), rnd.choice(words)
            s = f"pub fn {a}_{b}_{i}_{n}(x: u64) -> u64 {{\n    // {a} {b} handling for unit {n}\n    x.wrapping_add({rnd.randint(1, 1 << 30)}) ^ {rnd.randint(1, 999)}\n}}\n"
            lines.append(s)
            size += len(s)
            n += 1
        (d / f"mod{i}.rs").write_text("".join(lines))
    (dst / "README.md").write_text("synthetic monorepo for bench/run.py\n")


class Workspace:
    def __init__(self, args):
        self.args = args
        base = Path(args.tmp) if args.tmp else Path(tempfile.gettempdir())
        base.mkdir(parents=True, exist_ok=True)
        self.dir = Path(tempfile.mkdtemp(prefix="gittem-bench-", dir=base))
        self.src = self.dir / "src"           # developer's working copy (also the hub's project)
        self.remote = self.dir / "remote.git"  # stands in for GitHub
        self.ci = self.dir / "ci"              # CI runner workspace (same path every run, like GHA)
        self.logs = self.dir / "logs"
        self.logs.mkdir()
        self.env = git_env()
        self.hub: Hub | None = None
        self.hub_start_s = None
        self.repo_label = args.repo

    def setup(self):
        log(f"workspace: {self.dir}")
        if self.args.repo == "fixture":
            make_rust_fixture(self.src)
        else:
            repo = Path(self.args.repo).expanduser().resolve()
            files = list_repo_files(repo)
            for f in files:
                d = self.src / f
                d.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(repo / f, d, follow_symlinks=False)
            log(f"copied {len(files)} files from {repo}")
        run("git init -q -b main && git add -A && git commit -q -m 'bench: initial import'", cwd=self.src, env=self.env)
        # A real push into an empty bare repo (no local-clone hardlinks shared with the working repo).
        run(f"git init -q --bare -b main {shlex.quote(str(self.remote))}", env=self.env)
        run(f"git remote add origin {shlex.quote('file://' + str(self.remote))} && git push -q -u origin main",
            cwd=self.src, env=self.env)
        self.src_bytes = dir_bytes(self.src) - dir_bytes(self.src / ".git")
        port = free_port(self.args.port)
        self.hub = Hub(Path(self.args.gm), self.dir / "gittem-home", self.src, port, self.logs)
        self.hub_start_s = self.hub.start()
        log(f"hub on :{port}, index ready in {self.hub_start_s:.2f}s")

    def commit_push(self, msg: str) -> dict:
        """Developer side of the baseline: commit and push. Returns time and pushed pack bytes."""
        r = run(f"git add -A && git commit -q -m {shlex.quote(msg)}", cwd=self.src, env=self.env)
        pack = subprocess.run("git rev-list --objects origin/main..HEAD | git pack-objects --stdout -q | wc -c",
                              shell=True, cwd=self.src, env=self.env, capture_output=True, text=True).stdout.strip()
        p = run("git push -q origin HEAD:main", cwd=self.src, env=self.env)
        return {"wall": r["wall"] + p["wall"], "bytes": int(pack or 0)}

    def ci_checkout(self, depth1: bool = True) -> dict:
        ws = self.ci / "ws"
        if ws.exists():
            shutil.rmtree(ws)
        self.ci.mkdir(exist_ok=True)
        depth = "--depth 1 " if depth1 else ""
        r = run(f"git clone -q {depth}{shlex.quote('file://' + str(self.remote))} {shlex.quote(str(ws))}", env=self.env)
        r["bytes"] = dir_bytes(ws / ".git" / "objects")
        return r

    def cleanup(self):
        if self.hub:
            self.hub.stop()
        if self.args.keep:
            log(f"kept {self.dir}")
        else:
            shutil.rmtree(self.dir, ignore_errors=True)


# ----------------------------------------------------------------------------- stories

def rust_target_file(src: Path) -> Path | None:
    if not (src / "Cargo.toml").exists():
        return None
    cands = []
    for dirpath, dirs, files in os.walk(src):
        dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
        if Path(dirpath).name == "src" and (Path(dirpath).parent / "Cargo.toml").exists():
            for f in ("lib.rs", "main.rs"):
                if f in files:
                    cands.append(Path(dirpath) / f)
                    break
    return sorted(cands, key=lambda p: (len(p.parts), str(p)))[0] if cands else None


def rust_edit(src: Path, i: int) -> str:
    f = rust_target_file(src)
    with open(f, "a") as fh:
        fh.write(f"""
#[cfg(test)]
mod gittem_bench_feature_{i} {{
    pub fn feature_{i}(x: u64) -> u64 {{
        x.wrapping_mul({i} + 3) ^ 0x5a
    }}

    #[test]
    fn feature_{i}_works() {{
        assert_eq!(feature_{i}(2), (2u64 * ({i} + 3)) ^ 0x5a);
    }}
}}
""")
    return str(f.relative_to(src))


def ts_project(src: Path, prefer: str | None = None) -> Path | None:
    """A pnpm project with src/ that depends on typescript (or the one named by --ts-dir)."""
    if prefer:
        return src / prefer if (src / prefer / "package.json").exists() else None
    for dirpath, dirs, files in os.walk(src):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS)
        d = Path(dirpath)
        if "pnpm-lock.yaml" in files and "package.json" in files and (d / "src").is_dir() \
                and '"typescript"' in (d / "package.json").read_text(errors="replace"):
            return d
    return None


def ts_command(proj_rel: str, proj: Path) -> str:
    tsconfig = "tsconfig.app.json" if (proj / "tsconfig.app.json").exists() else "tsconfig.json"
    cd = f"cd {shlex.quote(proj_rel)} && " if proj_rel not in ("", ".") else ""
    return (f"{cd}pnpm install --frozen-lockfile --prefer-offline --reporter=silent && "
            f"pnpm exec tsc --noEmit -p {tsconfig}")


def ts_edit(src: Path, proj: Path, i: int) -> str:
    d = proj / "src" / "lib"
    d.mkdir(parents=True, exist_ok=True)
    f = d / f"gittem-bench-feature-{i}.ts"
    f.write_text(f"export function feature{i}(x: number): number {{\n  return (x * {i + 3}) ^ 0x5a;\n}}\n")
    return str(f.relative_to(src))


def story_remote_test(ws: Workspace, kind: str, reps: int) -> dict:
    src, hub = ws.src, ws.hub
    notes = []
    if kind == "rust":
        tf = rust_target_file(src)
        if not tf or not shutil.which("cargo"):
            return {"skipped": "no Cargo workspace (or cargo missing) in the target repo"}
        cmd = ws.args.rust_cmd
        edit = lambda i: rust_edit(src, i)  # noqa: E731
        cache_dir = "target"
        notes.append(f"command: `{cmd}`; each rep appends a new function + unit test to `{tf.relative_to(src)}`")
    else:
        proj = ts_project(src, ws.args.ts_dir)
        if not proj or not shutil.which("pnpm"):
            return {"skipped": "no pnpm project with src/ (or pnpm missing) in the target repo"}
        rel = str(proj.relative_to(src))
        cmd = ts_command(rel, proj)
        edit = lambda i: ts_edit(src, proj, i)  # noqa: E731
        cache_dir = None
        notes.append(f"command: `{cmd}`; each rep adds a new exported function in `{rel}/src/lib/`")
        notes.append("pnpm store is the machine's own (already warm) in every variant: the baseline's store-cache "
                     "download is not measured, so the baseline is favoured here")
    tcmd = timed_cmd(cmd)
    samples: dict[str, list[dict]] = {k: [] for k in
                                      ("baseline-ci-cold", "baseline-ci-cached", "gittem-node-cold", "gittem-node-warm", "local-warm")}
    failed_once: set[str] = set()

    def fail_note(label: str, msg: str):
        if label not in failed_once:  # one note per variant is enough
            failed_once.add(label)
            notes.append(f"{label} failed: `{' '.join(msg.split())[-240:]}`")

    node_name = "bench-sync"
    node = hub.start_node(node_name)
    hub_pid = hub.procs["hub"].pid

    def gittem_job(label: str):
        c0 = proc_cpu(hub_pid) + proc_cpu(hub.node_pid(node_name))
        r = hub.run_job(tcmd, node, sync=True)
        overhead_cpu = proc_cpu(hub_pid) + proc_cpu(hub.node_pid(node_name)) - c0
        ok = r["status"] == "succeeded"
        if not ok:
            fail_note(label, f"job {r['status']} (exit {r['exit_code']}): {r['tail'][-300:]}")
        samples[label].append({
            "ok": ok, "total": r["total"], "dispatch": r["dispatch"], "sync": r["sync_s"], "run": r["run"],
            "cpu": (r["cmd_cpu"] or 0) + overhead_cpu, "overhead_cpu": overhead_cpu,
            "bytes": sync_bytes(r), "first_output": r["first_output"],
        })

    def baseline(label: str, push: dict, restore: bool):
        co = ws.ci_checkout()
        cache = {"wall": None, "cpu": 0.0, "bytes": 0}
        cache_tar = ws.dir / "cache" / f"{kind}.tar"
        if restore and cache_tar.exists():
            cache = run(f"tar -xf {shlex.quote(str(cache_tar))} -C {shlex.quote(str(ws.ci / 'ws'))}")
            cache["bytes"] = cache_tar.stat().st_size
        b = run(tcmd, cwd=ws.ci / "ws", check=False)
        ok = b["code"] == 0
        if not ok:
            fail_note(label, f"exit {b['code']}: {(b['out'] + b['err'])[-300:]}")
        samples[label].append({
            "ok": ok, "total": (push["wall"] or 0) + co["wall"] + (cache["wall"] or 0) + b["wall"],
            "push": push["wall"], "checkout": co["wall"], "cache_restore": cache["wall"], "run": b["wall"],
            "cpu": co["cpu"] + cache["cpu"] + b["cpu"],
            "bytes": push["bytes"] + co["bytes"] + cache["bytes"],
        })

    # 1. cold: a machine that has never built this project.
    log(f"[{kind}] gittem: first job on a fresh node (cold)")
    gittem_job("gittem-node-cold")
    for k in range(ws.args.cold_reps):
        log(f"[{kind}] baseline: CI run without a dependency cache ({k + 1}/{ws.args.cold_reps})")
        baseline("baseline-ci-cold", {"wall": None, "bytes": 0}, restore=False)
    if cache_dir and (ws.ci / "ws" / cache_dir).exists():
        (ws.dir / "cache").mkdir(exist_ok=True)
        r = run(f"tar -cf {shlex.quote(str(ws.dir / 'cache' / (kind + '.tar')))} {cache_dir}", cwd=ws.ci / "ws")
        notes.append(f"CI cache saved once after the cold run: {(ws.dir / 'cache' / (kind + '.tar')).stat().st_size / 1e6:.0f} MB "
                     f"uncompressed tar of `{cache_dir}/`, {r['wall']:.1f}s (post-job step, not on the path to green)")
    log(f"[{kind}] warming the local checkout")
    run(tcmd, cwd=src, check=False)

    # 2. warm: N sequential small features, each verified before the next.
    edited = []
    for i in range(1, reps + 1):
        edited.append(edit(i))
        order = ["gittem", "baseline", "local"]
        random.Random(i).shuffle(order)  # spread machine noise across variants
        push = None
        for v in order:
            if v == "gittem":
                gittem_job("gittem-node-warm")
            elif v == "baseline":
                push = ws.commit_push(f"bench feature {kind} {i}")
                baseline("baseline-ci-cached" if cache_dir else "baseline-ci-cold", push, restore=bool(cache_dir))
            else:
                r = run(tcmd, cwd=src, check=False)
                samples["local-warm"].append({"ok": r["code"] == 0, "total": r["wall"], "run": r["wall"], "cpu": r["cpu"], "bytes": 0})
        log(f"[{kind}] rep {i}/{reps}: " + ", ".join(
            f"{k}={samples[k][-1]['total']:.1f}s" for k in ("baseline-ci-cached", "baseline-ci-cold", "gittem-node-warm", "local-warm")
            if samples[k] and (k != "baseline-ci-cold" or not cache_dir)))
    if not cache_dir:
        samples.pop("baseline-ci-cached")
    return {"samples": {k: v for k, v in samples.items() if v}, "notes": notes, "edited": sorted(set(edited))}


def story_code_sync(ws: Workspace, reps: int) -> dict:
    hub, notes = ws.hub, []
    s: dict[str, list[dict]] = {k: [] for k in ("git-clone-full", "git-clone-shallow", "gittem-snapshot-download",
                                                "gittem-fresh-node-first-job", "git-fetch-after-change", "gittem-sync-after-change")}
    hub_pid = hub.procs["hub"].pid
    for i in range(reps):
        for label, depth in (("git-clone-full", False), ("git-clone-shallow", True)):
            r = ws.ci_checkout(depth1=depth)
            s[label].append({"total": r["wall"], "cpu": r["cpu"], "bytes": r["bytes"]})
        t0 = time.perf_counter()
        c0 = proc_cpu(hub_pid)
        b = hub.get("/repo/snapshot", raw=True)
        s["gittem-snapshot-download"].append({"total": time.perf_counter() - t0, "cpu": proc_cpu(hub_pid) - c0, "bytes": len(b)})
        name = f"bench-fresh-{i}"
        node = hub.start_node(name)
        r = hub.run_job("true", node, sync=True)
        s["gittem-fresh-node-first-job"].append({"total": r["total"], "sync": r["sync_s"], "bytes": sync_bytes(r)})
        # one-line change, then the existing clone / node catches up
        clone = ws.ci / "ws"
        with open(ws.src / "README.md", "a") as fh:
            fh.write(f"\nbench change {i}\n")
        push = ws.commit_push(f"bench readme {i}")
        f = run("git fetch -q origin && git reset -q --hard origin/main", cwd=clone, env=ws.env)
        s["git-fetch-after-change"].append({"total": f["wall"], "cpu": f["cpu"], "bytes": push["bytes"]})
        r = hub.run_job("true", node, sync=True)
        s["gittem-sync-after-change"].append({"total": r["total"], "sync": r["sync_s"], "bytes": sync_bytes(r)})
        hub.stop_node(name)
    notes.append(f"repo working tree: {ws.src_bytes / 1e6:.1f} MB, history: {run('git rev-list --count HEAD', cwd=ws.src, env=ws.env)['out'].strip()} commits "
                 "(the copy has a short history; real repos with long history make full clones larger)")
    notes.append("git transfers are file:// (pack protocol, no network); snapshot is HTTP on localhost")
    return {"samples": {k: v for k, v in s.items() if v}, "notes": notes}


def story_snapshot_scale(ws: Workspace, reps: int) -> dict:
    hub, notes = ws.hub, []
    big = ws.dir / "big"
    files = ws.args.big_files
    t0 = time.perf_counter()
    make_big_tree(big, files, 8)
    run("git init -q -b main && git add -A && git commit -q -m init", cwd=big, env=ws.env)
    remote = ws.dir / "big-remote.git"
    run(f"git init -q --bare -b main {shlex.quote(str(remote))}", env=ws.env)
    run(f"git remote add origin {shlex.quote('file://' + str(remote))} && git push -q -u origin main", cwd=big, env=ws.env)
    size = dir_bytes(big) - dir_bytes(big / ".git")
    log(f"[scale] synthetic tree: {files} files, {size / 1e6:.0f} MB ({time.perf_counter() - t0:.1f}s to generate)")
    t0 = time.time()
    proj = hub.post("/projects", {"path": str(big), "name": "bench-big"})
    pid = proj["id"]

    def ready():
        for p in hub.get("/projects")["projects"]:
            if p["id"] == pid and p["status"] in ("ready", "error"):
                return p
        return None
    p = hub.wait(ready, 600, "big project index")
    index_s = time.time() - t0
    node = hub.start_node("bench-sync")
    s: dict[str, list[dict]] = {k: [] for k in ("git-clone-shallow", "gittem-snapshot-download", "gittem-node-first-sync",
                                                "git-fetch-after-change", "gittem-sync-after-change")}
    hub_pid = hub.procs["hub"].pid
    clone = ws.dir / "big-clone"
    for i in range(reps):
        if clone.exists():
            shutil.rmtree(clone)
        r = run(f"git clone -q --depth 1 {shlex.quote('file://' + str(remote))} {shlex.quote(str(clone))}", env=ws.env)
        s["git-clone-shallow"].append({"total": r["wall"], "cpu": r["cpu"], "bytes": dir_bytes(clone / ".git" / "objects")})
        t1, c0 = time.perf_counter(), proc_cpu(hub_pid)
        b = hub.get(f"/repo/snapshot?project={pid}", raw=True)
        s["gittem-snapshot-download"].append({"total": time.perf_counter() - t1, "cpu": proc_cpu(hub_pid) - c0, "bytes": len(b)})
        del b
        snapdir = ws.dir / "gittem-home" / "node" / "bench-sync" / "snapshots" / pid
        if snapdir.exists():
            shutil.rmtree(snapdir)
        r = hub.run_job("true", node, sync=True, project=pid)
        s["gittem-node-first-sync"].append({"total": r["total"], "sync": r["sync_s"], "bytes": sync_bytes(r)})
        f = big / "src" / "pkg000" / "mod0.rs"
        with open(f, "a") as fh:
            fh.write(f"\npub fn bench_change_{i}() {{}}\n")
        run(f"git commit -q -am change{i}", cwd=big, env=ws.env)
        pack = subprocess.run("git rev-list --objects origin/main..HEAD | git pack-objects --stdout -q | wc -c",
                              shell=True, cwd=big, env=ws.env, capture_output=True, text=True).stdout.strip()
        run("git push -q origin HEAD:main", cwd=big, env=ws.env)
        fr = run("git fetch -q origin && git reset -q --hard origin/main", cwd=clone, env=ws.env)
        s["git-fetch-after-change"].append({"total": fr["wall"], "cpu": fr["cpu"], "bytes": int(pack or 0)})
        r = hub.run_job("true", node, sync=True, project=pid)
        s["gittem-sync-after-change"].append({"total": r["total"], "sync": r["sync_s"], "bytes": sync_bytes(r)})
    summ = p.get("summary") or {}
    notes.append(f"synthetic tree: {files} Rust-like files, {size / 1e6:.0f} MB working tree, 1 commit; generated text compresses "
                 "better than typical source, so real snapshots would be larger")
    notes.append(f"hub indexed it in {index_s:.1f}s wall ({summ.get('files')} files, {summ.get('symbols')} symbols, "
                 f"index duration_ms={summ.get('duration_ms')})")
    try:
        hub.request("DELETE", f"/projects/{pid}")
    except Exception:  # noqa: BLE001
        pass
    return {"samples": {k: v for k, v in s.items() if v}, "notes": notes, "extra": {"index_s": index_s, "summary": summ}}


def sync_bytes(r: dict) -> int:
    """Bytes the node received for the job's sync, from its log line (to 0.1 KB/MB)."""
    return round((r.get("snapshot_mb") or 0) * 1e6)


def rg_available() -> bool:
    return shutil.which("rg") is not None


def pick_symbols(hub: Hub, n: int) -> list[dict]:
    """The most-referenced named symbols: mostly unique names, plus up to 2 with several definitions
    (agents do ask about those, and name-based lookup is weakest there)."""
    top = hub.get("/code/symbols?q=&limit=400")
    unique, ambiguous, seen = [], [], set()
    for s in top:
        name = s["name"]
        if s["kind"] not in ("function", "method", "struct", "enum", "trait", "class", "interface", "type") or len(name) < 5:
            continue
        if name in seen:
            continue
        seen.add(name)
        defs = sum(1 for x in hub.get(f"/code/symbols?q={urllib.parse.quote(name)}&limit=100") if x["name"] == name)
        (unique if defs == 1 else ambiguous).append(s)
        if len(unique) >= n and len(ambiguous) >= 2:
            break
    k = min(2, len(ambiguous))
    return (unique[: n - k] + ambiguous[:k] + unique[n - k:] + ambiguous[k:])[:n]


def read_windows(src: Path, hits: dict[str, list[int]], ctx: int) -> int:
    total = 0
    for path, lines in hits.items():
        try:
            content = (src / path).read_text(errors="replace").splitlines(keepends=True)
        except OSError:
            continue
        keep = set()
        for ln in lines:
            keep.update(range(max(0, ln - 1 - ctx), min(len(content), ln + ctx)))
        total += sum(len(content[i]) for i in keep)
    return total


def answer(text: str):
    """The JSON at the start of a tool's text, without the notes after it."""
    return json.JSONDecoder().raw_decode(text)[0]


def story_symbol_lookup(ws: Workspace, n: int) -> dict:
    hub, src, notes = ws.hub, ws.src, []
    if not rg_available():
        return {"skipped": "ripgrep (rg) not installed"}
    mcp = Mcp(hub)
    _, tools_line, _ = mcp.call_raw("tools/list", {})
    syms = pick_symbols(hub, n)
    rows, s = [], {k: [] for k in ("baseline-grep+read-files", "baseline-grep+read-windows", "gittem-symbol_context", "gittem-search+context")}
    for sym in syms:
        name = sym["name"]
        r = run(f"rg -n -w --no-heading --color never -- {shlex.quote(name)} .", cwd=src, check=False)
        grep_out = re.sub(r"^\./", "", r["out"], flags=re.M)
        hits: dict[str, list[int]] = {}
        for line in grep_out.splitlines():
            parts = line.split(":", 2)
            if len(parts) >= 2 and parts[1].isdigit():
                hits.setdefault(parts[0], []).append(int(parts[1]))
        full = sum((src / p).stat().st_size for p in hits if (src / p).exists())
        win = read_windows(src, hits, 20)
        text, lat, err = mcp.tool("symbol_context", {"name": name})
        detail = {} if err else answer(text)
        calls, ambiguous, in_candidates = 1, bool(detail.get("ambiguous")), None
        if ambiguous:
            # The agent picks the intended definition from the candidates and asks again.
            want = f"{sym['path']}:{sym['line']}"
            cand = next((c for c in detail["candidates"] if c["at"] == want), None)
            in_candidates = cand is not None
            if cand:
                t2, l2, e2 = mcp.tool("symbol_context", {"id": cand["id"]})
                text, lat, calls = text + t2, lat + l2, 2
                detail = {} if e2 else answer(t2)
        resolved = detail.get("symbol", {})
        refs = detail.get("references", [])
        if isinstance(refs, dict):  # grouped by file
            ref_paths = [f["path"] for f in refs.get("by_file", [])] + refs.get("other_files", [])
            n_refs = refs.get("total", 0)
        else:
            ref_paths = [x["path"] for x in refs]
            n_refs = len(refs)
        stext, slat, _ = mcp.tool("search_symbols", {"query": name, "limit": 5})
        found = answer(stext) if stext.startswith("[") else []
        sid = next((x["id"] for x in found if x["name"] == name), found[0]["id"] if found else None)
        ctext, clat, _ = mcp.tool("symbol_context", {"id": sid}) if sid else ("", 0.0, True)
        defs = sum(1 for x in hub.get(f"/code/symbols?q={urllib.parse.quote(name)}&limit=50") if x["name"] == name)
        rows.append({
            "symbol": name, "kind": sym["kind"], "path": f"{sym['path']}:{sym['line']}", "definitions": defs,
            "rg_lines": len(grep_out.splitlines()), "rg_files": len(hits), "gm_refs": n_refs,
            "gm_files": refs.get("files") if isinstance(refs, dict) else len(set([resolved.get("path")] + ref_paths) - {None}),
            "gm_resolved_ok": resolved.get("name") == name and resolved.get("path") == sym["path"],
            "gm_ambiguous": ambiguous, "gm_calls": calls,
            "grep_bytes": len(grep_out), "full_bytes": full, "win_bytes": win,
            "gm_bytes": len(text), "gm2_bytes": len(stext) + len(ctext),
            "gm_compact_bytes": len(json.dumps(detail, separators=(",", ":"))) if detail else 0,
            "gm_ms": lat * 1000, "gm2_ms": (slat + clat) * 1000, "rg_ms": r["wall"] * 1000,
        })
        s["baseline-grep+read-files"].append({"bytes": len(grep_out) + full, "calls": 1 + len(hits), "total": r["wall"]})
        s["baseline-grep+read-windows"].append({"bytes": len(grep_out) + win, "calls": 1 + len(hits), "total": r["wall"]})
        s["gittem-symbol_context"].append({"bytes": len(text), "calls": calls, "total": lat})
        s["gittem-search+context"].append({"bytes": len(stext) + len(ctext), "calls": 2, "total": slat + clat})
    mcp.close()
    notes.append(f"MCP tool schemas (`tools/list`) cost {len(tools_line)} bytes once per agent session")
    notes.append("baseline time is ripgrep only; an agent also spends one model turn per tool call (`calls`), "
                 "which dominates real latency and is not measured here")
    notes.append("both sides match references by name (gittem's index is name-based today); `gm_resolved_ok` = "
                 "symbol_context-by-name resolved the intended definition")
    notes.append("bytes/4 is a rough token estimate; ambiguous names take 2 calls (candidates, then the chosen id)")
    return {"samples": s, "notes": notes, "rows": rows}


def story_orientation(ws: Workspace, top: int) -> dict:
    hub, src = ws.hub, ws.src
    files = sorted(hub.get("/code/files"), key=lambda f: -f["fan_in"])[:top]
    listing = run("rg --files ." if rg_available() else "git ls-files", cwd=src, check=False)["out"]
    listing = re.sub(r"^\./", "", listing, flags=re.M)
    readme = next((src / n for n in ("README.md", "README", "readme.md") if (src / n).exists()), None)
    rb = readme.stat().st_size if readme else 0
    full = sum((src / f["path"]).stat().st_size for f in files)
    mcp = Mcp(hub)
    summ, l1, _ = mcp.tool("code_summary", {})
    outl, lat = 0, l1
    for f in files:
        t, l, _ = mcp.tool("file_outline", {"path": f["path"]})
        outl += len(t)
        lat += l
    mcp.close()
    s = {
        "baseline-list+readme+read-files": [{"bytes": len(listing) + rb + full, "calls": 2 + len(files)}],
        "gittem-summary+outlines": [{"bytes": len(summ) + outl, "calls": 1 + len(files), "total": lat}],
        "gittem-summary+outlines+readme": [{"bytes": len(summ) + outl + rb, "calls": 2 + len(files), "total": lat}],
    }
    notes = [f"the {top} files with the highest fan-in: " + ", ".join(f"`{f['path']}`" for f in files),
             "an outline is not the code: an agent still reads the files it will change, so this is an upper bound on savings",
             "file_outline returns one compact entry per symbol (id, kind, name, line range, container)"]
    return {"samples": s, "notes": notes}


def story_dispatch(ws: Workspace, reps: int) -> dict:
    hub = ws.hub
    wd = hub.start_node("bench-wd", workdir=ws.src)
    sn = hub.start_node("bench-sync")
    s = {k: [] for k in ("local-sh", "gittem-job-checkout-node", "gittem-job-snapshot-node", "gittem-mcp-run_job")}
    mcp = Mcp(hub)
    for _ in range(reps):
        r = run("true")
        s["local-sh"].append({"total": r["wall"]})
        j = hub.run_job("true", wd)
        s["gittem-job-checkout-node"].append({"total": j["total"], "dispatch": j["dispatch"]})
        j = hub.run_job("true", sn, sync=True)
        s["gittem-job-snapshot-node"].append({"total": j["total"], "dispatch": j["dispatch"], "sync": j["sync_s"]})
        _, lat, err = mcp.tool("run_job", {"command": "true", "node": wd})
        s["gittem-mcp-run_job"].append({"total": lat, "ok": not err})
    mcp.close()
    notes = ["`true` isolates gittem's fixed cost; local-sh is the floor (no second machine involved)",
             "hub, nodes and client are on one machine, so no network latency is included",
             "MCP run_job waits on the hub's events for the job to finish (no polling)"]
    return {"samples": s, "notes": notes}


def story_index(ws: Workspace, reps: int) -> dict:
    hub, notes = ws.hub, []
    summ = hub.get("/code/summary")
    s = {k: [] for k in ("hub-start-to-index-ready", "reindex-after-change", "search_symbols-query", "symbol-detail-query")}
    s["hub-start-to-index-ready"].append({"total": ws.hub_start_s})
    tf = rust_target_file(ws.src) or next(iter(ws.src.glob("*.md")), None)
    for i in range(reps):
        if tf:
            with open(tf, "a") as fh:
                fh.write(f"\n// bench reindex {i}\n")
        t0 = time.perf_counter()
        hub.post("/code/reindex", {})
        s["reindex-after-change"].append({"total": time.perf_counter() - t0})
    names = [x["name"] for x in hub.get("/code/symbols?q=&limit=60")]
    for name in names[:50]:
        t0 = time.perf_counter()
        found = hub.get(f"/code/symbols?q={urllib.parse.quote(name)}&limit=20")
        s["search_symbols-query"].append({"total": time.perf_counter() - t0})
        if found:
            t0 = time.perf_counter()
            hub.get(f"/code/symbols/{found[0]['id']}")
            s["symbol-detail-query"].append({"total": time.perf_counter() - t0})
    notes.append(f"index: {summ['files']} files, {summ['symbols']} symbols, {summ['edges']} edges, "
                 f"index build {summ['duration_ms']} ms; every reindex is a full rebuild (no incremental update yet)")
    notes.append("spec target (§15): graph context/impact query p50 under 150 ms")
    return {"samples": s, "notes": notes}


def story_agent_rules(ws: Workspace) -> dict:
    rep = ws.hub.get("/rules")
    files = [f for f in rep.get("files", []) if not f.get("personal")]
    if not files:
        return {"skipped": "the target repo has no agent instruction files (CLAUDE.md, AGENTS.md, .cursor/rules, ...)"}
    mcp = Mcp(ws.hub)
    s = {}
    for agent in ("claude", "codex", "cursor"):
        mine = [f for f in files if agent in f.get("agents", [])]
        text, lat, _ = mcp.tool("agent_rules", {"agent": agent})
        s[f"baseline-{agent}-reads-its-files"] = [{"bytes": sum(f["size"] for f in mine), "calls": len(mine)}]
        s[f"gittem-agent_rules-{agent}"] = [{"bytes": len(text), "calls": 1, "total": lat}]
    mcp.close()
    warnings = [f for f in rep.get("findings", []) if f.get("severity") == "warning"]
    return {"samples": s, "notes": [f"{len(files)} instruction files, {len(rep.get('unified', []))} unified rules, "
                                    f"{len(warnings)} inconsistencies an agent reading only its own file would miss"]}


# ----------------------------------------------------------------------------- report

METRICS = [  # key, header, kind
    ("total", "time (s)", "s"), ("dispatch", "dispatch (s)", "s"), ("push", "push (s)", "s"), ("checkout", "checkout (s)", "s"),
    ("cache_restore", "cache restore (s)", "s"), ("sync", "sync (s)", "s"), ("run", "build+test (s)", "s"),
    ("cpu", "CPU (s)", "s"), ("bytes", "bytes moved", "B"), ("calls", "tool calls", "n"),
]


def fmt(v, kind):
    if v is None:
        return "–"
    if kind == "B":
        return f"{v / 1e6:.2f} MB" if v >= 1e5 else f"{v / 1e3:.1f} KB" if v >= 1000 else f"{int(v)} B"
    if kind == "n":
        return f"{v:g}"
    if v < 0.01:
        return f"{v * 1000:.1f} ms"
    return f"{v * 1000:.0f} ms" if v < 1 else f"{v:.2f}"


def summarize(result: dict) -> dict:
    out = {}
    for variant, samples in result.get("samples", {}).items():
        m = {}
        for key, _, _ in METRICS:
            xs = [x[key] for x in samples if x.get(key) is not None]
            if xs:
                m[key] = stats(xs)
        m["failed"] = sum(1 for x in samples if x.get("ok") is False)
        out[variant] = m
    return out


def to_markdown(results: dict) -> str:
    meta = results["meta"]
    L = [f"# gittem workflow benchmarks: results ({meta['date']})", "",
         "Generated by `bench/run.py`. Stories: [`bench/stories.md`](../stories.md). Methodology and caveats: "
         "[`bench/README.md`](../README.md).", "",
         f"- machine: {meta['machine']}", f"- target repo: `{meta['repo']}` ({meta['repo_files']} files)",
         f"- gm: `{meta['gm']}` ({meta['gm_version']})", f"- reps: {meta['reps']} (cold runs: {meta['cold_reps']})",
         f"- load average at start / end: {meta['load_start']} / {meta.get('load_end')}",
         f"- total runtime: {meta.get('runtime_s', 0):.0f} s", "",
         "All numbers are **measured** on one machine: baseline \"CI\" and gittem nodes run locally, so neither side pays "
         "real network or queueing costs. Cells are median (p90 if more than 2 samples). Time is wall clock.", ""]
    for sid, r in results["stories"].items():
        title, refs = STORIES[sid]
        L.append(f"## {sid}: {title}")
        L.append(f"Stories: {', '.join(refs)}")
        L.append("")
        if "skipped" in r:
            L += [f"Skipped: {r['skipped']}.", ""]
            continue
        if "error" in r:
            L += [f"Error: `{r['error']}`", ""]
            continue
        summ = r["summary"]
        used = [(k, h, kind) for k, h, kind in METRICS if any(k in m for m in summ.values())]
        L.append("| variant | n | " + " | ".join(h for _, h, _ in used) + " |")
        L.append("|---|---|" + "---|" * len(used))
        for variant, m in summ.items():
            n = max((m[k]["n"] for k, _, _ in used if k in m), default=0)
            cells = []
            for k, _, kind in used:
                if k not in m:
                    cells.append("–")
                    continue
                st = m[k]
                c = fmt(st["median"], kind)
                if st["n"] > 2 and kind != "n" and abs(st["p90"] - st["median"]) / max(abs(st["median"]), 1e-9) > 0.02:
                    c += f" ({fmt(st['p90'], kind)})"
                cells.append(c)
            fail = f" ⚠ {m['failed']} failed" if m.get("failed") else ""
            L.append(f"| {variant}{fail} | {n} | " + " | ".join(cells) + " |")
        L.append("")
        for d in r.get("derived", []):
            L.append(f"- **derived:** {d}")
        if r.get("rows"):
            L += ["", "<details><summary>per symbol</summary>", "",
                  "| symbol | kind | defs | rg lines / files | gittem refs / files | resolved | grep+files | grep+windows | symbol_context | gittem ms |",
                  "|---|---|---|---|---|---|---|---|---|---|"]
            for x in r["rows"]:
                L.append(f"| `{x['symbol']}` | {x['kind']} | {x['definitions']} | {x['rg_lines']} / {x['rg_files']} | "
                         f"{x['gm_refs']} / {x['gm_files']} | {'yes' if x['gm_resolved_ok'] else 'no'} | "
                         f"{fmt(x['grep_bytes'] + x['full_bytes'], 'B')} | {fmt(x['grep_bytes'] + x['win_bytes'], 'B')} | "
                         f"{fmt(x['gm_bytes'], 'B')} | {x['gm_ms']:.1f} |")
            L += ["", "</details>"]
        for n in r.get("notes", []):
            L.append(f"- {n}")
        L.append("")
    return "\n".join(L) + "\n"


def derive(sid: str, r: dict, reps: int) -> list[str]:
    summ, d = r.get("summary", {}), []
    med = lambda v, k="total": summ.get(v, {}).get(k, {}).get("median")  # noqa: E731
    if sid in ("remote-test-rust", "remote-test-ts"):
        base = med("baseline-ci-cached") or med("baseline-ci-cold")
        which = "CI with a restored target/ cache" if med("baseline-ci-cached") else "CI (fresh clone + pnpm install)"
        g, loc = med("gittem-node-warm"), med("local-warm")
        if base and g:
            d.append(f"time to green, warm gittem node vs {which}: {base:.1f}s → {g:.1f}s ({base / g:.1f}x faster, "
                     f"{base - g:.1f}s saved per change)")
            if sid == "remote-test-rust":
                d.append(f"S04, ship 5 small features sequentially (5 × median): baseline {5 * base:.0f}s vs gittem {5 * g:.0f}s "
                         "(derived from the per-change runs; excludes CI queue time and human wait)")
        if g and loc:
            d.append(f"gittem overhead vs running it yourself on the same machine (S23): {g - loc:+.2f}s "
                     f"({g:.2f}s vs {loc:.2f}s)")
        cold_b, cold_g = med("baseline-ci-cold"), med("gittem-node-cold")
        if cold_b and cold_g and sid == "remote-test-rust":
            d.append(f"cold (S03, first build on a new machine): baseline {cold_b:.1f}s, gittem {cold_g:.1f}s; "
                     "both build every dependency, gittem has no shared cache yet (§5.4)")
    if sid == "symbol-lookup":
        b, w, g = med("baseline-grep+read-files", "bytes"), med("baseline-grep+read-windows", "bytes"), med("gittem-symbol_context", "bytes")
        if b and g:
            d.append(f"context per lookup: grep + read files {b / 1e3:.1f} KB, grep + ±20-line windows {w / 1e3:.1f} KB, "
                     f"gittem symbol_context {g / 1e3:.1f} KB ({b / g:.1f}x / {w / g:.1f}x less); ≈{b / 4:.0f} vs ≈{g / 4:.0f} tokens")
    if sid in ("code-sync", "snapshot-scale"):
        gf, gs = med("git-fetch-after-change", "bytes"), med("gittem-sync-after-change", "bytes")
        if gf and gs:
            d.append(f"after a one-line change, git moves {fmt(gf, 'B')} and gittem's sync sends {fmt(gs, 'B')} "
                     f"({gs / max(gf, 1):.1f}x)")
    return d


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--story", action="append", choices=DEFAULT_ORDER, help="run only these stories (repeatable)")
    ap.add_argument("--reps", type=int, default=5, help="repetitions for warm runs (default 5)")
    ap.add_argument("--cold-reps", type=int, default=1, help="repetitions for cold builds (default 1)")
    ap.add_argument("--repo", default=str(ROOT), help="repo to benchmark (copied first), or 'fixture'")
    ap.add_argument("--gm", default=str(ROOT / "target" / "release" / "gm"), help="gm binary")
    ap.add_argument("--tmp", default=None, help="parent dir for the temp workspace (default: system temp)")
    ap.add_argument("--port", type=int, default=7450, help="first port to try for the bench hub")
    ap.add_argument("--rust-cmd", default="cargo test --workspace", help="Rust build+test command")
    ap.add_argument("--ts-dir", default=None, help="pnpm project for remote-test-ts (default: first with typescript)")
    ap.add_argument("--symbols", type=int, default=10, help="symbols for symbol-lookup")
    ap.add_argument("--big-files", type=int, default=10000, help="files in the synthetic monorepo (8 KB each)")
    ap.add_argument("--quick", action="store_true", help="2 reps, 2000-file synthetic monorepo")
    ap.add_argument("--out", default=str(ROOT / "bench" / "results"), help="results directory")
    ap.add_argument("--keep", action="store_true", help="keep the temp workspace")
    args = ap.parse_args()
    if args.quick:
        args.reps, args.big_files = min(args.reps, 2), min(args.big_files, 2000)
    gm = Path(args.gm)
    if not gm.exists():
        sys.exit(f"gm binary not found at {gm}: build it with `cargo build --release -p gm` or pass --gm")
    stories = args.story or DEFAULT_ORDER
    started = time.time()
    ws = Workspace(args)
    results = {"meta": {
        "date": dt.datetime.now().strftime("%Y-%m-%d %H:%M"),
        "machine": f"{platform.system()} {platform.release()} {platform.machine()}, {os.cpu_count()} CPUs",
        "repo": args.repo, "gm": str(gm),
        "gm_version": subprocess.run([str(gm), "--version"], capture_output=True, text=True).stdout.strip(),
        "reps": args.reps, "cold_reps": args.cold_reps,
        "load_start": " ".join(f"{x:.1f}" for x in os.getloadavg()),
        "tools": {t: bool(shutil.which(t)) for t in ("git", "cargo", "pnpm", "rg")},
    }, "stories": {}}
    try:
        ws.setup()
        results["meta"]["repo_files"] = len(list_repo_files(ws.src))
        for sid in stories:
            log(f"=== {sid}: {STORIES[sid][0]}")
            t0 = time.time()
            try:
                if sid == "remote-test-rust":
                    r = story_remote_test(ws, "rust", args.reps)
                elif sid == "remote-test-ts":
                    r = story_remote_test(ws, "ts", args.reps)
                elif sid == "code-sync":
                    r = story_code_sync(ws, min(args.reps, 3))
                elif sid == "snapshot-scale":
                    r = story_snapshot_scale(ws, min(args.reps, 3))
                elif sid == "symbol-lookup":
                    r = story_symbol_lookup(ws, args.symbols)
                elif sid == "orientation":
                    r = story_orientation(ws, 5)
                elif sid == "dispatch":
                    r = story_dispatch(ws, max(args.reps, 10))
                elif sid == "index":
                    r = story_index(ws, args.reps)
                else:
                    r = story_agent_rules(ws)
            except Exception as e:  # noqa: BLE001 - keep going, report the error
                log(f"{sid} failed: {e}")
                r = {"error": str(e)[:500]}
            r["seconds"] = time.time() - t0
            if "samples" in r:
                r["summary"] = summarize(r)
                r["derived"] = derive(sid, r, args.reps)
            results["stories"][sid] = r
    finally:
        ws.cleanup()
    results["meta"]["load_end"] = " ".join(f"{x:.1f}" for x in os.getloadavg())
    results["meta"]["runtime_s"] = time.time() - started
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    stamp = dt.datetime.now().strftime("%Y-%m-%d-%H%M")
    (out / f"{stamp}.json").write_text(json.dumps(results, indent=1, default=str))
    md = to_markdown(results)
    (out / "latest.md").write_text(md)
    log(f"wrote {out / (stamp + '.json')} and {out / 'latest.md'}")
    print(md)


if __name__ == "__main__":
    main()
