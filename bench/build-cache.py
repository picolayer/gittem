#!/usr/bin/env python3
"""Does a compile cache shared between worktrees pay off for a Rust repository?

Builds one repository from scratch in several checkouts and prints wall time, CPU time and disk
use for each: no cache, sccache with an empty cache (what turning it on costs), sccache filled by
another checkout (each with sccache's own settings and with what `gm cache on` sets), a copy of a built target/ (what `gm worktree new` gives), and one edited file
rebuilt with and without the cache. CPU time includes what sccache's server runs.

    python3 bench/build-cache.py /path/to/repo [--jobs 3] [--copy web/dist] [--touch src/lib.rs]

The repository is cloned, never built in. sccache gets a cache folder and a port of its own, so
the one you use every day isn't touched. Results are in bench/build-cache.md.
"""
import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run(cmd, cwd, env):
    """Seconds of wall and CPU time of `cmd` and what it started."""
    t = time.time()
    p = subprocess.Popen(cmd, cwd=cwd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    err = p.stderr.read()
    _, status, ru = os.wait4(p.pid, 0)
    p.returncode = os.waitstatus_to_exitcode(status)
    if p.returncode:
        sys.exit(f"{' '.join(cmd)} failed in {cwd}:\n{err.decode()[-3000:]}")
    return time.time() - t, ru.ru_utime + ru.ru_stime


def disk(path):
    """MB on disk, as `du` counts it (blocks a copy-on-write clone shares are counted again)."""
    out = subprocess.run(["du", "-sk", str(path)], capture_output=True, text=True).stdout.split()
    return int(out[0]) / 1024 if out else 0


class Server:
    """sccache's server, as a child process, so its CPU time can be read when it stops."""

    def __init__(self, env):
        self.env = env
        self.p = subprocess.Popen(
            ["sccache"], env={**env, "SCCACHE_START_SERVER": "1", "SCCACHE_NO_DAEMON": "1"},
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        time.sleep(1.5)

    def stop(self):
        out = subprocess.run(["sccache", "--show-stats", "--stats-format", "json"], env=self.env, capture_output=True)
        stats = json.loads(out.stdout or b"{}").get("stats", {})
        rss = subprocess.run(["ps", "-o", "rss=", "-p", str(self.p.pid)], capture_output=True, text=True).stdout
        subprocess.run(["sccache", "--stop-server"], env=self.env, capture_output=True)
        try:
            for _ in range(50):
                pid, _, ru = os.wait4(self.p.pid, os.WNOHANG)
                if pid:
                    break
                time.sleep(0.1)
            else:
                self.p.send_signal(signal.SIGTERM)
                _, _, ru = os.wait4(self.p.pid, 0)
        finally:
            self.p.returncode = 0
        count = lambda k: sum(stats.get(k, {}).get("counts", {}).values())
        return ru.ru_utime + ru.ru_stime, {
            "hits": count("cache_hits"), "misses": count("cache_misses"),
            "not cached": stats.get("not_cached", {}), "server MB": int(rss or 0) // 1024,
        }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("repo", type=Path)
    ap.add_argument("--jobs", default=str(os.cpu_count()))
    ap.add_argument("--copy", action="append", default=[], help="an untracked folder the build needs")
    ap.add_argument("--touch", help="a source file to edit for the rebuild (default: none)")
    ap.add_argument("--build", default="cargo build --locked --workspace")
    ap.add_argument("--gm", default=str(ROOT / "target/debug/gm"))
    ap.add_argument("--work", type=Path, help="where to build (default: a temporary folder, removed at the end)")
    a = ap.parse_args()
    repo = a.repo.resolve()
    work = Path(tempfile.mkdtemp(prefix="gm-build-cache-", dir=a.work)).resolve()
    cmd = a.build.split()
    base = {k: v for k, v in os.environ.items() if not k.startswith(("SCCACHE_", "CARGO_INCREMENTAL", "RUSTC_W"))}
    base["CARGO_BUILD_JOBS"] = a.jobs
    port = int(os.environ.get("SCCACHE_SERVER_PORT", "4397"))

    def checkout(name):
        d = work / name
        subprocess.run(["git", "clone", "-q", "--shared", str(repo), str(d)], check=True)
        for c in a.copy:
            shutil.copytree(repo / c, d / c)
        return d

    def plain(_):
        return {**base, "RUSTC_WRAPPER": "sccache", "SCCACHE_DIR": str(work / "plain-cache"), "SCCACHE_CACHE_SIZE": "8G",
                "SCCACHE_SERVER_PORT": str(port)}

    def gittem(d):
        """The variables a shell in `d` gets from `gm cache env`."""
        env = {**base, "GITTEM_HOME": str(work / "home"), "GITTEM_HUB": "http://127.0.0.1:9"}
        subprocess.run([a.gm, "cache", "on", "sccache", "--size", "8G"], cwd=d, env=env, check=True, capture_output=True)
        out = subprocess.run(["sh", "-c", 'eval "$("$0" cache env)" && env -0', a.gm], cwd=d, env=env, check=True, capture_output=True)
        env = dict(x.split("=", 1) for x in out.stdout.decode().split("\0") if "=" in x)
        # The benchmark runs the server itself, to read its CPU time.
        subprocess.run(["sccache", "--stop-server"], env=env, capture_output=True)
        return env

    rows = []

    def row(what, d, env, server=False):
        s = Server(env) if server else None
        wall, cpu = run(cmd, d, env)
        r = {"what": what, "wall s": round(wall, 1)}
        if s:
            more, stats = s.stop()
            cpu += more
            r.update(stats)
        r["cpu s"] = round(cpu, 1)
        r["target MB"] = round(disk(d / "target"))
        if "SCCACHE_DIR" in env:
            r["cache MB"] = round(disk(env["SCCACHE_DIR"]))
        r["load"] = round(os.getloadavg()[0])
        rows.append(r)
        print(json.dumps(r), flush=True)

    def edit(what, d, env, server=False):
        if a.touch:
            with open(d / a.touch, "a") as f:
                f.write("\n// edited\n")
            row(what, d, env, server)

    try:
        subprocess.run(["cargo", "fetch", "--locked"], cwd=checkout("plain"), check=True, capture_output=True)
        row("no cache", work / "plain", base)
        d = checkout("copy")
        t = time.time()
        clone = ["cp", "-Rcp"] if sys.platform == "darwin" else ["cp", "-a", "--reflink=auto"]
        subprocess.run([*clone, str(work / "plain/target"), str(d / "target")], check=True)
        print(f"# copied target/ in {time.time() - t:.1f} s", flush=True)
        row("copied target/", d, base)
        row("copied target/, then sccache turned on", d, gittem(d), True)
        shutil.rmtree(d)
        shutil.rmtree(work / "home")
        edit("one file edited, no cache", work / "plain", base)
        shutil.rmtree(work / "plain")
        for name, env in (("its own settings", plain), ("gittem's settings", gittem)):
            d = checkout("first")
            row(f"sccache, empty ({name})", d, env(d), True)
            edit(f"one file edited, sccache ({name})", d, env(d), True)
            shutil.rmtree(d)
            d = checkout("second")
            row(f"sccache, filled by another checkout ({name})", d, env(d), True)
            shutil.rmtree(d)
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
