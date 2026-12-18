"""Shared helpers for the context-engine benchmark (runs inside the gm-newdev VM).

Layout in the VM (CTX=~/ctx):
  $CTX/src/<repo>                pristine clones of the benchmark repositories
  $CTX/tools/<tool>              clones of the tools at pinned commits
  $CTX/arms/<arm>/home           throwaway HOME (and XDG dirs) per arm
  $CTX/arms/<arm>/work/<repo>    the arm's own working copy of a repository
  $CTX/results/*.jsonl           one row per measurement
"""
import json, os, signal, subprocess, time, re, shutil, statistics
from pathlib import Path

CTX = Path(os.environ.get("CTX", Path.home() / "ctx"))
RESULTS = CTX / "results"
# Round 3 and later keep their data and results in subfolders: CTX_ROUND=r3 reads data/r3/ and
# writes results/r3/. Without it, rounds 1 and 2 run as before.
ROUND = os.environ.get("CTX_ROUND", "")
# Every command an arm runs is killed (with its whole process group) after this many seconds.
TIMEOUT = int(os.environ.get("CTX_TIMEOUT", "3600"))

REPOS = {
    # name: (url, commit) -- filled in by setup; read from $CTX/repos.json
}


def repos():
    d = json.loads((CTX / "repos.json").read_text())
    extra = CTX / "data/r3/repos.json"
    if extra.exists():
        d.update(json.loads(extra.read_text()))
    return d


def data_path(name):
    return CTX / "data" / ROUND / name if ROUND else CTX / "data" / name


def results_path(name):
    return RESULTS / ROUND / name if ROUND else RESULTS / name


def lang_of(repo):
    """The language of a benchmark repository, by its folder name: python, go, rust, ts, js or cs."""
    return repos().get(Path(repo).name, {}).get("lang", "python")


def arm_home(arm):
    return CTX / "arms" / arm / "home"


def arm_env(arm, extra=None):
    """A clean environment for one arm: its own HOME and XDG dirs, telemetry off, no keys."""
    home = arm_home(arm)
    for d in ["", ".config", ".local/share", ".cache", ".local/state", ".local/bin", "tmp"]:
        (home / d).mkdir(parents=True, exist_ok=True)
    path = [str(home / ".local/bin"), str(home / ".npm-global/bin"), str(home / "go/bin"), str(home / ".bun/bin"),
            "/opt/node/bin", "/opt/bun/bin", str(Path.home() / ".cargo/bin"), "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]
    env = {
        "HOME": str(home),
        "USER": os.environ.get("USER", "user"),
        "LANG": "C.UTF-8",
        "PATH": ":".join(path),
        "TMPDIR": str(home / "tmp"),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_DATA_HOME": str(home / ".local/share"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "XDG_STATE_HOME": str(home / ".local/state"),
        "npm_config_prefix": str(home / ".npm-global"),
        "npm_config_cache": str(home / ".npm"),
        "UV_TOOL_DIR": str(home / ".local/share/uv/tools"),
        "UV_TOOL_BIN_DIR": str(home / ".local/bin"),
        "UV_CACHE_DIR": str(home / ".cache/uv"),
        "UV_PYTHON_INSTALL_DIR": str(home / ".local/share/uv/python"),
        "GOPATH": str(home / "go"),
        "GOMODCACHE": str(home / "go/pkg/mod"),
        "GOCACHE": str(home / ".cache/go-build"),
        "GOTOOLCHAIN": "auto",
        # the Rust toolchain installed for the VM user, used read-only; crates download into the arm
        "RUSTUP_HOME": str(Path.home() / ".rustup"),
        "CARGO_HOME": str(home / ".cargo"),
        # telemetry off everywhere it can be switched off
        "DO_NOT_TRACK": "1",
        "CODEGRAPH_TELEMETRY": "0",
        "REPOWISE_TELEMETRY_DISABLED": "1",
        "SERENA_USAGE_REPORTING": "false",
        "GITNEXUS_TELEMETRY": "0",
        "GRAPHIFY_TELEMETRY": "0",
        "GORTEX_TELEMETRY": "0",
        "SGX_VECTORS": "0",
        "NO_UPDATE_NOTIFIER": "1",
        "npm_config_update_notifier": "false",
    }
    if extra:
        env.update(extra)
    return env


def _run_group(cmd, env=None, cwd=None, timeout=None, input=None, shell=False):
    """subprocess.run, but in its own process group, all of which is killed on a timeout (a tool's
    children would otherwise keep running and skew the next measurement)."""
    p = subprocess.Popen(cmd, env=env, cwd=cwd, stdin=subprocess.PIPE if input is not None else subprocess.DEVNULL,
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, shell=shell,
                         executable="/bin/bash" if shell else None, start_new_session=True)
    try:
        out, err = p.communicate(input=input, timeout=timeout)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except OSError:
            pass
        p.communicate()
        raise
    return subprocess.CompletedProcess(cmd, p.returncode, out, err)


def run(cmd, env=None, cwd=None, timeout=None, input=None, check=False):
    t = time.perf_counter()
    p = _run_group(cmd, env=env, cwd=cwd, timeout=timeout, input=input, shell=isinstance(cmd, str))
    dt = time.perf_counter() - t
    if check and p.returncode != 0:
        raise RuntimeError(f"{cmd!r} exited {p.returncode}: {p.stderr[-2000:]}")
    return p, dt


def timed_v(cmd, env=None, cwd=None, timeout=None):
    """Run under /usr/bin/time -v; return (proc, wall_s, peak_rss_kb)."""
    full = ["/usr/bin/time", "-v", "-o", "/tmp/ctx_time.txt"] + (["bash", "-c", cmd] if isinstance(cmd, str) else cmd)
    t = time.perf_counter()
    p = _run_group(full, env=env, cwd=cwd, timeout=timeout)
    wall = time.perf_counter() - t
    rss = None
    try:
        m = re.search(r"Maximum resident set size \(kbytes\): (\d+)", Path("/tmp/ctx_time.txt").read_text())
        rss = int(m.group(1)) if m else None
    except FileNotFoundError:
        pass
    return p, wall, rss


def du(*paths):
    total = 0
    for p in paths:
        p = Path(p)
        if not p.exists():
            continue
        if p.is_file():
            total += p.stat().st_size
            continue
        for root, dirs, files in os.walk(p):
            for f in files:
                try:
                    total += os.lstat(os.path.join(root, f)).st_size
                except OSError:
                    pass
    return total


def emit(file, **row):
    out = results_path(file)
    out.parent.mkdir(parents=True, exist_ok=True)
    row.setdefault("ts", time.strftime("%Y-%m-%dT%H:%M:%S"))
    with open(out, "a") as f:
        f.write(json.dumps(row) + "\n")
    print(json.dumps(row), flush=True)


def pct(xs, q):
    xs = sorted(xs)
    if not xs:
        return None
    k = (len(xs) - 1) * q
    lo, hi = int(k), min(int(k) + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


def versions():
    return json.loads((CTX / "versions.json").read_text()) if (CTX / "versions.json").exists() else {}


def fresh_copy(repo, arm, commit=None):
    """The arm's own working copy of a repository (a full clone from the pristine one)."""
    src = CTX / "src" / repo
    dst = CTX / "arms" / arm / "work" / repo
    if not dst.exists():
        dst.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["git", "clone", "-q", str(src), str(dst)], check=True)
    if commit:
        subprocess.run(["git", "-C", str(dst), "checkout", "-q", "-f", commit], check=True)
    return dst
