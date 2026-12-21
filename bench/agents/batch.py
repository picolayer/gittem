#!/usr/bin/env python3
"""Run every scenario in both arms, a few times each, a few at a time.

    python3 bench/agents/batch.py --scenario bench/agents/scenarios/pilot.json --agent claude \\
        --model claude-haiku-5-5 --seeds 3 --parallel 3 --tests

Each run is `run.py` with its own hub port. Runs of one scenario in the two arms go next to each
other, so both see the same machine load. Then `report.py` sums them up.
"""

import argparse
import itertools
import json
import subprocess
import sys
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--scenario", required=True)
    ap.add_argument("--id", action="append", help="only this scenario; repeatable")
    ap.add_argument("--arm", action="append", choices=["baseline", "gittem"], help="default both")
    ap.add_argument("--agent", choices=["replay", "claude"], default="replay")
    ap.add_argument("--model", default="claude-haiku-5-5")
    ap.add_argument("--seeds", type=int, default=3)
    ap.add_argument("--parallel", type=int, default=3)
    ap.add_argument("--budget", type=int, default=1800)
    ap.add_argument("--work")
    ap.add_argument("--gm")
    ap.add_argument("--tests", action="store_true")
    args = ap.parse_args()
    ids = args.id or [s["id"] for s in json.loads(Path(args.scenario).read_text())["scenarios"]]
    arms = args.arm or ["baseline", "gittem"]
    jobs = [(i, a, n) for n, i, a in itertools.product(range(1, args.seeds + 1), ids, arms)]
    free = list(range(args.parallel))
    lock = threading.Lock()
    sem = threading.Semaphore(args.parallel)

    def one(job):
        sid, arm, seed = job
        with lock:
            slot = free.pop()
        cmd = [sys.executable, str(HERE / "run.py"), "--scenario", args.scenario, "--id", sid, "--arm", arm,
               "--agent", args.agent, "--model", args.model, "--seed", str(seed), "--budget", str(args.budget),
               "--port", str(7450 + slot)]
        cmd += ["--work", args.work] if args.work else []
        cmd += ["--gm", args.gm] if args.gm else []
        cmd += ["--tests"] if args.tests else []
        try:
            r = subprocess.run(cmd, capture_output=True, text=True)
            tail = (r.stdout.strip().splitlines() or [""])[-1] if r.returncode == 0 else r.stderr.strip()[-400:]
            print(f"{sid} {arm} s{seed}: {'ok' if r.returncode == 0 else 'FAILED'} {tail}", flush=True)
        finally:
            with lock:
                free.append(slot)
            sem.release()

    threads = []
    for job in jobs:
        sem.acquire()
        t = threading.Thread(target=one, args=(job,))
        t.start()
        threads.append(t)
    for t in threads:
        t.join()


if __name__ == "__main__":
    main()
