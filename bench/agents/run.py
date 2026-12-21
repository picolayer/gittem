#!/usr/bin/env python3
"""Several agents at once on a public repository, with gittem and without.

A scenario (from `mine.py`, picked into `scenarios/*.json`) names pull requests that really met:
two that changed the same lines while both were open, one that used what another added, or one
whose base moved under it. Each becomes an agent's task, from the same base commit, each agent in
its own worktree, at the same time. When an agent finishes, its branch goes through a merge queue
into `main`, as a team's would; a conflict sends the agent back once to bring its branch up to
date. Upstream commits the scenario names land on `main` while the agents work.

Two arms, same model, prompts and budget:
- `baseline`: Claude Code with git worktrees, told other developers are working too.
- `gittem`: the same, with gittem's plugin (hooks and MCP tools) and a hub on the repository.

A hub runs in both arms. In `baseline` the agents can't see it; it only records when gittem would
have flagged the overlap, so both arms are measured the same way.

`--agent replay` runs no model: each "agent" applies its pull request's own upstream diff after a
delay and commits. It checks the harness and gittem's detection on real collisions, for free.

    python3 bench/agents/run.py --scenario bench/agents/scenarios/pilot.json --id gin-context-getters \\
        --arm gittem --agent replay
    python3 bench/agents/run.py ... --arm baseline --agent claude --model claude-sonnet-5-5

Each run writes `<work>/runs/<stamp>-<id>-<arm>/result.json` and the agents' transcripts.
`--agent claude` runs a coding agent that runs commands: run it in an isolated machine (see
README.md), never on a workstation with credentials it shouldn't reach.
"""

import argparse
import datetime
import fcntl
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
PLUGIN = ROOT / "plugins" / "gittem"

PROMPT = """You are one of {n} developers working on this repository at the same time, each on their own
branch and task. Others may change the same code while you work, and `main` moves.

Your task ({branch}):

{task}

Work in this checkout on branch `{branch}`. When you're done:
1. make sure the change builds and its tests pass;
2. commit it on `{branch}` (don't push, don't open a pull request);
3. stop. Your branch then goes to the merge queue into `main`.
"""

RETRY = """Your branch `{branch}` couldn't be merged into `main`: {why}.
`main` is now at `origin/main` (run `git fetch origin`). Bring your branch up to date with it, keep
your change working, commit, and stop."""


def sh(cmd, cwd=None, check=True, env=None, input=None, timeout=None):
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, env=env, input=input, timeout=timeout)
    if check and r.returncode:
        raise RuntimeError(f"{' '.join(map(str, cmd))} in {cwd}: {r.stderr.strip()[:600]}")
    return r.stdout


def git(cwd, *args, check=True):
    return sh(["git", "-c", "user.name=bench", "-c", "user.email=bench@example.invalid", *args], cwd=cwd, check=check)


def now():
    return time.monotonic()


class Hub:
    """A gittem hub on the run's repository, in its own home and port."""

    def __init__(self, gm, repo, home, port):
        self.gm, self.repo, self.home, self.port = gm, repo, home, port
        self.url = f"http://127.0.0.1:{port}"
        home.mkdir(parents=True, exist_ok=True)
        self.token = secrets.token_hex(24)
        self.env = dict(os.environ, GITTEM_HOME=str(home), GITTEM_HUB=self.url, GITTEM_TOKEN=self.token,
                        GITTEM_FETCH="off", GITTEM_DIAGNOSTICS="off")
        self.log = open(home / "hub.log", "w")
        self.p = subprocess.Popen([gm, "hub", "--listen", f"127.0.0.1:{port}", "--repo", str(repo), "--name", "bench",
                                   "--token", self.token], env=self.env, stdout=self.log, stderr=subprocess.STDOUT)
        for _ in range(120):
            try:
                urllib.request.urlopen(self.url + "/api/health", timeout=1)
                break
            except OSError:
                time.sleep(0.5)

    def get(self, path):
        req = urllib.request.Request(self.url + path)
        if self.token:
            req.add_header("Authorization", f"Bearer {self.token}")
        with urllib.request.urlopen(req, timeout=30) as r:
            return json.loads(r.read())

    def stop(self):
        self.p.terminate()
        try:
            self.p.wait(10)
        except subprocess.TimeoutExpired:
            self.p.kill()
        self.log.close()


def prepare(scn, work, src):
    """A bare `origin` at the base, a clone of it, and a worktree per agent on its own branch."""
    origin = work / "origin.git"
    sh(["git", "clone", "-q", "--bare", "--no-tags", str(src), str(origin)])
    git(origin, "update-ref", "refs/heads/main", scn["base"])
    git(origin, "symbolic-ref", "HEAD", "refs/heads/main")
    repo = work / "repo"
    sh(["git", "clone", "-q", "--no-tags", "-b", "main", str(origin), str(repo)])
    wts = {}
    for a in scn["agents"]:
        wt = work / f"wt-{a['name']}"
        git(repo, "worktree", "add", "-q", "-b", a["branch"], str(wt), "origin/main")
        wts[a["name"]] = wt
    return origin, repo, wts


def pr_diff(src, commit):
    return sh(["git", "diff", "--binary", f"{commit}^1", commit], cwd=src)


def replay_agent(a, wt, src, log, delay, hold):
    """Applies the PR's own upstream change after `delay` seconds and commits it `hold` seconds
    later: an agent's edits sit in its worktree for a while before it finishes."""
    time.sleep(delay)
    patch = pr_diff(src, a["merge_commit"])
    r = subprocess.run(["git", "apply", "--check", "--whitespace=nowarn"], cwd=wt, input=patch, text=True, capture_output=True)
    # When the scenario's base isn't the PR's own parent, apply the hunks that fit and drop the rest
    # (a three-way apply would commit conflict markers).
    subprocess.run(["git", "apply", "--reject", "--whitespace=nowarn"], cwd=wt, input=patch, text=True, capture_output=True)
    if r.returncode:
        for rej in wt.rglob("*.rej"):
            rej.unlink()
    time.sleep(hold)
    git(wt, "add", "-A")
    git(wt, "commit", "-q", "-m", f"replay #{a['pr']}", check=False)
    log.write(json.dumps({"type": "replay", "applied_cleanly": r.returncode == 0}) + "\n")
    return {"exit": 0, "applied_cleanly": r.returncode == 0}


def claude_agent(a, wt, prompt, log, env, model, budget_s, plugin, resume=None):
    cmd = ["claude", "-p", prompt, "--output-format", "stream-json", "--verbose", "--model", model,
           "--permission-mode", "bypassPermissions"]
    if plugin:
        cmd += ["--plugin-dir", str(PLUGIN)]
    else:
        cmd += ["--strict-mcp-config", "--mcp-config", '{"mcpServers":{}}']
    if resume:
        cmd += ["--resume", resume]
    t0 = now()
    p = subprocess.Popen(cmd, cwd=wt, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    session, result = None, {}
    tools = {}
    try:
        for line in p.stdout:
            log.write(line)
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            if ev.get("type") == "system" and ev.get("session_id"):
                session = ev["session_id"]
            if ev.get("type") == "assistant":
                for c in (ev.get("message") or {}).get("content") or []:
                    if c.get("type") == "tool_use":
                        tools[c["name"]] = tools.get(c["name"], 0) + 1
            if ev.get("type") == "result":
                result = ev
            if now() - t0 > budget_s:
                p.kill()
                break
        p.wait(30)
    finally:
        if p.poll() is None:
            p.kill()
    usage = result.get("usage") or {}
    return {"exit": p.returncode, "session": session, "seconds": round(now() - t0, 1),
            "turns": result.get("num_turns"), "cost_usd": result.get("total_cost_usd"),
            "input_tokens": usage.get("input_tokens"), "output_tokens": usage.get("output_tokens"),
            "cache_read_tokens": usage.get("cache_read_input_tokens"),
            "cache_write_tokens": usage.get("cache_creation_input_tokens"),
            "tools": tools, "gittem_tools": sum(n for t, n in tools.items() if "gittem" in t),
            "timed_out": now() - t0 > budget_s}


def merge(origin, scratch, branch_ref, wt):
    """Merges the agent's branch into origin's main, as a merge queue would. Returns (ok, why)."""
    if scratch.exists():
        shutil.rmtree(scratch)
    sh(["git", "clone", "-q", "--no-tags", "-b", "main", str(origin), str(scratch)])
    git(scratch, "fetch", "-q", str(wt), f"{branch_ref}:refs/heads/incoming")
    if git(scratch, "rev-list", "--count", "main..incoming").strip() == "0":
        return False, "the branch has no commits of its own"
    r = subprocess.run(["git", "-c", "user.name=bench", "-c", "user.email=bench@example.invalid", "merge", "--no-ff", "-q",
                        "-m", f"Merge {branch_ref}", "incoming"], cwd=scratch, capture_output=True, text=True)
    if r.returncode:
        files = git(scratch, "diff", "--name-only", "--diff-filter=U", check=False).split()
        return False, "it conflicts with main in " + ", ".join(files[:6])
    git(scratch, "push", "-q", "origin", "main")
    return True, ""


def watch_conflicts(hub, out, stop, t0):
    """Polls the hub for overlaps between the agents' worktrees; records when each first showed."""
    while not stop.is_set():
        try:
            v = hub.get("/api/conflicts")
        except Exception as e:  # noqa: BLE001 - the hub may be busy; try again
            out.setdefault("errors", []).append(str(e)[:200]) if len(out.get("errors", [])) < 5 else None
            v = None
        if v is not None and "polls" not in out:
            out["polls"] = 0
        if v is not None:
            out["polls"] += 1
            out["last_keys"] = sorted(v)[:20]
            out["work_seen"] = len(v.get("work") or [])
        if v is not None:
            t = round(now() - t0, 1)
            for o in v.get("overlaps") or []:
                key = f"overlap_{o.get('risk', '?')}"
                if key not in out:
                    out[key] = {"after_s": t, "sample": json.dumps(o)[:600]}
            if (v.get("breaks") or []) and "breaks" not in out:
                out["breaks"] = {"after_s": t, "sample": json.dumps(v["breaks"])[:600]}
            if any(w.get("base_conflicts") for w in v.get("work") or []) and "rebase_now" not in out:
                out["rebase_now"] = {"after_s": t, "sample": json.dumps([w for w in v["work"] if w.get("base_conflicts")])[:600]}
        stop.wait(5)


def failed_tests(out):
    """Names of failing tests in a test run's output: pytest's `FAILED x::y`, Go's `--- FAIL: TestX`
    and `FAIL pkg`, vitest's `FAIL file > test`. A build error fails the package."""
    names = re.findall(r"^(?:FAILED|ERROR) (\S+)", out, re.M)
    names += re.findall(r"^\s*--- FAIL: (\S+)", out, re.M)
    names += re.findall(r"^FAIL\s+(\S+)", out, re.M)
    names += re.findall(r"^\s*(?:FAIL|×)\s+(\S+\.(?:test|spec)\.\w+(?: > .+?)?)(?:\s+\d+ms)?\s*$", out, re.M)
    return sorted(set(names))


NEW_DEF = re.compile(r"^\+\s*(?:pub\s+)?(?:async\s+)?(?:def|class|fn|func(?:\s*\([^)]*\))?|function|struct|interface|type)\s+([A-Za-z_]\w{3,})")


def new_names(src_repo, base, ref):
    out = sh(["git", "diff", "-U0", f"{base}...{ref}"], cwd=src_repo, check=False)
    return {m.group(1) for l in out.splitlines() if (m := NEW_DEF.match(l))}


def first_tip(repo, branch):
    """The branch as its agent first wrote it: its tip before its first rebase, reset or merge."""
    log = sh(["git", "reflog", "show", "--format=%H %gs", branch], cwd=repo, check=False).splitlines()[::-1]
    tip = None
    for line in log:
        h, _, what = line.partition(" ")
        if tip and what.startswith(("rebase", "reset", "merge", "pull", "cherry-pick")):
            break
        tip = h
    return tip


def own_names(repo, ref, excludes):
    """What the branch's own commits define anew: not the commits it got from the others' branches."""
    out = sh(["git", "log", "-p", "-U0", "--no-merges", "--format=", ref, *[f"^{x}" for x in excludes]], cwd=repo, check=False)
    return {m.group(1) for l in out.splitlines() if (m := NEW_DEF.match(l))}


def twice(run, scn):
    """Definitions two agents both added: `written` in their first pass (they did the same work),
    and `kept` by both branches' own commits at merge (the result has two). Names the base has
    already aren't counted. Needs the run's folder (its worktrees and `final` clone)."""
    agents = scn["agents"]
    if len(agents) < 2:
        return {"written": [], "kept": []}
    wt = {a["name"]: run / f"wt-{a['name']}" for a in agents}
    first = [new_names(wt[a["name"]], scn["base"], first_tip(wt[a["name"]], a["branch"]) or a["branch"]) for a in agents]
    kept = [own_names(run / "final", f"origin/{a['branch']}", [scn["base"]] + [f"origin/{o['branch']}" for o in agents if o is not a])
            for a in agents]

    def fresh(names):
        return sorted(n for n in names if subprocess.run(["git", "grep", "-q", "-w", "-e", n, scn["base"]], cwd=run / "final",
                                                          capture_output=True).returncode != 0)
    return {"written": fresh(set.intersection(*first)), "kept": fresh(set.intersection(*kept))}


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--scenario", required=True)
    ap.add_argument("--id", required=True)
    ap.add_argument("--arm", choices=["baseline", "gittem"], required=True)
    ap.add_argument("--agent", choices=["replay", "claude"], default="replay")
    ap.add_argument("--model", default="claude-sonnet-5-5")
    ap.add_argument("--budget", type=int, default=1800, help="seconds per agent session")
    ap.add_argument("--gm", default=shutil.which("gm") or str(ROOT / "target/release/gm"))
    ap.add_argument("--port", type=int, default=7450)
    ap.add_argument("--hold", type=int, default=90, help="replay: seconds an applied change stays uncommitted")
    ap.add_argument("--move-at", type=int, help="land main's moves this many seconds after an agent first changes a file (default 30)")
    ap.add_argument("--work", default=os.environ.get("GM_AGENTS_DIR", "/tmp/gm-agents"))
    ap.add_argument("--seed", type=int, default=1, help="which repeat of this scenario and arm this is (a label)")
    ap.add_argument("--tests", action="store_true", help="run the scenario's test command on the result (runs the repository's code)")
    args = ap.parse_args()

    scns = json.loads(Path(args.scenario).read_text())
    scn = next(s for s in scns["scenarios"] if s["id"] == args.id)
    work_root = Path(args.work)
    src = work_root / "src" / scn["repo"].replace("/", "__")
    # Runs of the same repository start together under batch.py: one clones, the rest wait.
    src.parent.mkdir(parents=True, exist_ok=True)
    with open(src.parent / f"{src.name}.lock", "w") as lk:
        fcntl.flock(lk, fcntl.LOCK_EX)
        if not src.exists():
            tmp = src.parent / f"{src.name}.partial"
            shutil.rmtree(tmp, ignore_errors=True)
            sh(["git", "clone", "-q", "--no-checkout", f"https://github.com/{scn['repo']}", str(tmp)])
            tmp.rename(src)
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    work = work_root / "runs" / f"{stamp}-{args.id}-{args.arm}-{args.agent}-s{args.seed}"
    work.mkdir(parents=True)
    origin, repo, wts = prepare(scn, work, src)
    hub = Hub(args.gm, repo, work / "home", args.port)
    env = dict(hub.env) if args.arm == "gittem" else {k: v for k, v in os.environ.items() if not k.startswith("GITTEM_")}
    env["PATH"] = f"{Path(args.gm).parent}{os.pathsep}{env.get('PATH', '')}"
    # Neither arm gets the signed-in account's claude.ai connectors (mail, chat, drives, GitHub):
    # they aren't under test, they cost every turn tokens, and the agents run without asking.
    env["ENABLE_CLAUDEAI_MCP_SERVERS"] = "false"
    result = {"scenario": scn, "arm": args.arm, "agent": args.agent, "seed": args.seed, "model": args.model if args.agent == "claude" else None,
              "stamp": stamp, "gm": sh([args.gm, "--version"]).strip(), "agents": {}, "queue": [], "main_moves": [],
              "hub_saw": {}}
    t0 = now()
    stop = threading.Event()
    watcher = threading.Thread(target=watch_conflicts, args=(hub, result["hub_saw"], stop, t0), daemon=True)
    watcher.start()
    lock = threading.Lock()
    finished = []

    def run_agent(a, i):
        log = open(work / f"agent-{a['name']}.jsonl", "a")
        wt = wts[a["name"]]
        if args.agent == "replay":
            r = replay_agent(a, wt, src, log, delay=a.get("replay_after_s", 15 + 30 * i), hold=args.hold)
        else:
            prompt = PROMPT.format(n=len(scn["agents"]), branch=a["branch"], task=a["task"])
            r = claude_agent(a, wt, prompt, log, env, args.model, args.budget, args.arm == "gittem")
        r["finished_s"] = round(now() - t0, 1)
        with lock:
            result["agents"][a["name"]] = r
            finished.append(a["name"])
            ok, why = merge(origin, work / "scratch", a["branch"], wt)
            # The checkout the hub serves sees main move, as a hub's fetch would.
            git(repo, "fetch", "-q", "origin", check=False)
            entry = {"agent": a["name"], "at_s": r["finished_s"], "merged": ok, "why": why}
            if not ok and args.agent == "claude" and "conflicts" in why:
                retry = claude_agent(a, wt, RETRY.format(branch=a["branch"], why=why), log, env, args.model,
                                     args.budget // 2, args.arm == "gittem", resume=r.get("session"))
                ok2, why2 = merge(origin, work / "scratch", a["branch"], wt)
                git(repo, "fetch", "-q", "origin", check=False)
                entry.update({"retry": retry, "merged_after_retry": ok2, "why_after_retry": why2})
            result["queue"].append(entry)
        log.close()

    def started():
        """Whether an agent has changed a file yet: main moves while the work is under way."""
        return any(git(wt, "status", "--porcelain", "--untracked-files=normal", check=False).strip() for wt in wts.values())

    def mover():
        for m in scn.get("main_moves", []):
            # When an agent first changes a file, `--move-at` seconds after that (default 30), or
            # at the scenario's time at the latest.
            latest = m["at_s"]
            while now() - t0 < latest and not started():
                time.sleep(2)
            if now() - t0 < latest:
                time.sleep(min(args.move_at if args.move_at is not None else 30, max(0, latest - (now() - t0))))
            with lock:
                scratch = work / "scratch-move"
                if scratch.exists():
                    shutil.rmtree(scratch)
                sh(["git", "clone", "-q", "--no-tags", "-b", "main", str(origin), str(scratch)])
                git(scratch, "fetch", "-q", str(src), m["commit"])
                r = subprocess.run(["git", "-c", "user.name=bench", "-c", "user.email=bench@example.invalid", "merge",
                                    "-q", "--no-edit", "FETCH_HEAD"], cwd=scratch, capture_output=True, text=True)
                if r.returncode == 0:
                    git(scratch, "push", "-q", "origin", "main")
                result["main_moves"].append({"commit": m["commit"], "at_s": round(now() - t0, 1), "landed": r.returncode == 0})
            # The checkout the hub serves follows main, as a developer's would.
            git(repo, "fetch", "-q", "origin", check=False)

    threads = [threading.Thread(target=run_agent, args=(a, i)) for i, a in enumerate(scn["agents"])]
    threads.append(threading.Thread(target=mover))
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    stop.set()
    watcher.join(10)

    # What the agents' work did together.
    final = work / "final"
    sh(["git", "clone", "-q", "--no-tags", "-b", "main", str(origin), str(final)])
    per = {a["name"]: new_names(final, scn["base"], f"origin/{a['branch']}") for a in scn["agents"]
           if git(final, "fetch", "-q", str(wts[a["name"]]), f"{a['branch']}:refs/remotes/origin/{a['branch']}", check=False) is not None}
    names = list(per.values())
    both = set.intersection(*names) if len(names) > 1 else set()
    result["duplicate_definitions"] = sorted(n for n in both if subprocess.run(
        ["git", "grep", "-q", "-w", "-e", n, scn["base"]], cwd=final, capture_output=True).returncode != 0)
    result["defined_twice"] = twice(work, scn)
    result["merged"] = sum(1 for q in result["queue"] if q["merged"] or q.get("merged_after_retry"))
    result["conflicts"] = sum(1 for q in result["queue"] if "conflicts" in q["why"])
    if args.tests and scn.get("test"):
        # Packages as of the base commit (`{base_date}`), and the same command on the base itself:
        # a result passes when it fails nothing the base passed.
        cmd = scn["test"].replace("{base_date}", git(src, "show", "-s", "--format=%cI", scn["base"]).strip())
        base_dir = work / "base"
        sh(["git", "clone", "-q", "--no-tags", "--no-checkout", str(origin), str(base_dir)])
        git(base_dir, "checkout", "-q", scn["base"])
        runs = {}
        for name, where in (("base", base_dir), ("result", final)):
            r = subprocess.run(cmd, shell=True, cwd=where, capture_output=True, text=True, timeout=1800)
            out = r.stdout + r.stderr
            runs[name] = {"exit": r.returncode, "failed": failed_tests(out), "tail": out[-2000:]}
        new = sorted(set(runs["result"]["failed"]) - set(runs["base"]["failed"]))
        result["tests"] = {"command": cmd, "exit": runs["result"]["exit"], "base_exit": runs["base"]["exit"],
                           "new_failures": new[:50], "tail": runs["result"]["tail"], "base_tail": runs["base"]["tail"][-600:],
                           "pass": runs["result"]["exit"] == 0 or (runs["base"]["exit"] != 0 and not new
                                                                   and bool(runs["result"]["failed"]))}
    try:
        # What gittem told each session, at which moment (item keys and sizes, not text).
        result["hub_context"] = hub.get("/api/context/ledger?limit=2000").get("entries")
    except Exception:  # noqa: BLE001 - the ledger is extra; a run without it still counts
        pass
    hub.stop()
    result["seconds"] = round(now() - t0, 1)
    (work / "result.json").write_text(json.dumps(result, indent=1) + "\n")
    print(json.dumps({k: result[k] for k in ("arm", "agent", "merged", "conflicts", "duplicate_definitions", "hub_saw", "seconds")}, indent=1))
    print(f"wrote {work / 'result.json'}", file=sys.stderr)


if __name__ == "__main__":
    main()
