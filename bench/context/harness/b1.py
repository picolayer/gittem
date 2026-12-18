"""B1 Index: full index time, size on disk, peak memory; then incremental freshness.

  python3 b1.py REPO ARM [ARM ...]
Run alone in the VM (nothing else running) so timings are not disturbed.
"""
import json, os, re, shutil, subprocess, sys, threading, time
from pathlib import Path

import arms, common
from common import emit, timed_v, du, repos

PROBES = {  # file, regex for the definition, the defined name
    "pytest": ("src/_pytest/pathlib.py", r"def fnmatch_ex\(", "fnmatch_ex"),
    "django": ("django/utils/text.py", r"def capfirst\(", "capfirst"),
    "caddy": ("listeners.go", r"func ParseNetworkAddress\(", "ParseNetworkAddress"),
}
KNOWN = {"pytest": "LogCaptureFixture", "django": "QuerySet", "caddy": "ParseNetworkAddress"}
# Round 3 repositories carry theirs in data/r3/repos.json: "probe": [file, regex, name], "known": name.
for _name, _r in repos().items():
    if "probe" in _r:
        PROBES[_name] = tuple(_r["probe"])
        KNOWN[_name] = _r["known"]
INDEX_TIMEOUT = int(os.environ.get("CTX_INDEX_TIMEOUT", "7200"))


class Sampler(threading.Thread):
    def __init__(self, patterns):
        super().__init__(daemon=True)
        self.patterns, self.peak, self.stop_ = patterns, 0, False

    def run(self):
        while not self.stop_:
            if self.patterns:
                self.peak = max(self.peak, arms._proc_hwm(self.patterns))
            time.sleep(0.1)


def row(arm, a, repo, metric, value, unit, **kw):
    emit("b1.jsonl", bench="B1", arm=arm, arm_version=a.version(), repo=repo, commit=repos()[repo]["commit"],
         metric=metric, value=value, unit=unit, **kw)


def full_index(arm, a, repo, r, label="cold"):
    if label == "cold":
        a.clean(r)
    a.start(None) if arm in ("gortex", "cbm") else None
    s = Sampler(a.daemon_patterns)
    s.start()
    try:
        p, wall, rss = timed_v(a.index_cmd(r), env=a.env(), cwd=r, timeout=INDEX_TIMEOUT)
    except subprocess.TimeoutExpired:
        s.stop_ = True
        s.join()
        a.stop()
        row(arm, a, repo, f"index_time_{label}", None, "s", ok=False, note=f"timeout: no index after {INDEX_TIMEOUT} s")
        row(arm, a, repo, f"peak_rss_{label}", round(s.peak / 1024, 1) if s.peak else None, "MiB", how="sampled until the timeout")
        return False
    time.sleep(0.3)
    s.stop_ = True
    s.join()
    peak = max(rss or 0, s.peak, arms._proc_hwm(a.daemon_patterns) if a.daemon_patterns else 0)
    ok = p.returncode == 0
    size = du(*a.index_paths(r))
    note = "" if ok else (p.stderr or p.stdout)[-800:]
    if p.returncode in (-9, 137):
        note = "killed (SIGKILL; out of memory?) " + note
    row(arm, a, repo, f"index_time_{label}", round(wall, 2), "s", ok=ok, note=note)
    row(arm, a, repo, f"peak_rss_{label}", round(peak / 1024, 1), "MiB", how="max(/usr/bin/time -v, VmHWM of daemon)" if a.daemon_patterns else "/usr/bin/time -v")
    if label == "cold":
        row(arm, a, repo, "index_size", round(size / 2**20, 1), "MiB", paths=[str(x) for x in a.index_paths(r)])
    return ok


def settle(a, limit=300, quiet=15):
    """gittem: wait until the hub reports every registered project ready (or failed), then `quiet` seconds more
    (its start-up scans), so the edit lands on a hub that has finished starting."""
    url = f"http://127.0.0.1:{a.port}/api/projects"
    t0, ps = time.perf_counter(), []
    while time.perf_counter() - t0 < limit:
        try:
            p = subprocess.run(["curl", "-s", "-H", f"Authorization: Bearer {a.token()}", url], capture_output=True, text=True, timeout=5)
            ps = json.loads(p.stdout).get("projects", [])
            if ps and all(x.get("status") in ("ready", "error") for x in ps):  # error: a copy removed after its run
                break
        except Exception:
            pass
        time.sleep(0.5)
    time.sleep(quiet)
    return len(ps)


def freshness(arm, a, repo, r, k=1, settled=False):
    rel, pat, name = PROBES[repo]
    f = Path(r) / rel
    src = f.read_text()
    probe = f"{name}_ctxprobe{k}"
    new, n = re.subn(pat, pat.replace("\\(", "(").replace(name, probe), src, count=1)
    assert n == 1, "probe definition not found"
    projects = None
    if arm == "gittem":
        a.start(r)
        if settled:
            projects = settle(a)
    time.sleep(1)
    t0 = time.perf_counter()
    f.write_text(new)
    found, how = False, a.fresh_mode
    try:
        if a.fresh_mode == "watcher":
            while time.perf_counter() - t0 < 120:
                if a.has_symbol(r, probe):
                    found = True
                    break
                time.sleep(0.1)
            dt = time.perf_counter() - t0
        else:
            upd = a.update(r)
            found = a.has_symbol(r, probe)
            dt = time.perf_counter() - t0
            how = f"command (update {upd:.2f}s, then query)"
        extra = {"projects": projects, "when": "after the hub finished starting (all projects ready, then 15 s)"} if settled else {}
        row(arm, a, repo, "freshness_settled" if settled else "freshness", round(dt, 2) if found else None, "s", reflected=found, how=how,
            probe=f"{rel}: {name} -> {probe}", **extra)
    finally:
        f.write_text(src)
        if a.fresh_mode != "watcher":
            a.update(r)
        if arm == "gittem":
            a.stop()


def main():
    repo = sys.argv[1]
    for arm in sys.argv[2:]:
        a = arms.get(arm)
        r = common.fresh_copy(repo, arm, repos()[repo]["commit"])
        subprocess.run(["git", "-C", str(r), "checkout", "-q", "-f", "--", "."])
        try:
            ok = full_index(arm, a, repo, r, "cold")
            if arm == "gittem":  # the parse cache makes a second full index cheap
                full_index(arm, a, repo, r, "warm")
            if ok:
                if arm == "gittem":
                    a.start(r)
                wired = a.has_symbol(r, KNOWN[repo])
                if arm == "gittem":
                    a.stop()
                row(arm, a, repo, "wired", wired, "bool", check=f"lookup of {KNOWN[repo]}")
                freshness(arm, a, repo, r)
                if arm == "gittem":  # round 3: the hub also loads every project it has seen; measure again once it has
                    freshness(arm, a, repo, r, k=2, settled=True)
        except Exception as e:
            row(arm, a, repo, "error", repr(e)[:800], "text")
        finally:
            a.stop()
            if os.environ.get("CTX_CLEAN_AFTER"):  # big repositories: drop the arm's copy and index
                a.clean(r)
                shutil.rmtree(r, ignore_errors=True)


if __name__ == "__main__":
    main()
