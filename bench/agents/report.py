#!/usr/bin/env python3
"""Sum up `run.py` results per scenario and arm, as Markdown.

    python3 bench/agents/report.py --work /tmp/gm-agents [--agent claude] [--since 20261221]
"""

import argparse
import json
import statistics
from collections import defaultdict
from pathlib import Path


def mean(xs):
    xs = [x for x in xs if x is not None]
    return statistics.mean(xs) if xs else None


def fmt(x, unit="", digits=0):
    if x is None:
        return "–"
    return f"{x:,.{digits}f}{unit}"


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--work", required=True)
    ap.add_argument("--agent", default="claude")
    ap.add_argument("--since", default="", help="only runs whose stamp is at least this (YYYYMMDD-HHMMSS)")
    args = ap.parse_args()
    groups = defaultdict(list)
    for f in sorted(Path(args.work, "runs").glob("*/result.json")):
        r = json.loads(f.read_text())
        if r.get("agent") != args.agent or r.get("stamp", "") < args.since:
            continue
        groups[(r["scenario"]["id"], r["arm"])].append(r)
    rows = []
    total = defaultdict(lambda: defaultdict(list))
    for (sid, arm), rs in sorted(groups.items()):
        agents = [a for r in rs for a in r["agents"].values()]
        n_agents = sum(len(r["scenario"]["agents"]) for r in rs)
        first_try = sum(1 for r in rs for q in r["queue"] if q["merged"])
        merged = sum(r["merged"] for r in rs)
        conflicts = sum(r["conflicts"] for r in rs)
        dups = sum(1 for r in rs if r["duplicate_definitions"])
        tests = [r["tests"].get("pass", r["tests"]["exit"] == 0) for r in rs if r.get("tests")]
        flagged = [min((v["after_s"] for k, v in r["hub_saw"].items() if isinstance(v, dict) and "after_s" in v), default=None) for r in rs]
        tokens = [sum((a.get(k) or 0) for k in ("input_tokens", "output_tokens", "cache_read_tokens", "cache_write_tokens")) for a in agents]
        row = {
            "scenario": sid, "arm": arm, "runs": len(rs),
            "merged first try": f"{first_try} of {n_agents}", "merged in the end": f"{merged} of {n_agents}",
            "conflicts at merge": conflicts, "runs with duplicate definitions": dups,
            "tests hold after the queue": f"{sum(tests)} of {len(tests)}" if tests else "–",
            "hub flagged (runs)": sum(1 for x in flagged if x is not None),
            "agent minutes": fmt(mean([a.get("seconds") for a in agents]) and mean([a.get("seconds") for a in agents]) / 60, digits=1),
            "tokens per agent": fmt(mean(tokens)),
            "cost per run (USD)": fmt(mean([sum(a.get("cost_usd") or 0 for a in r["agents"].values()) for r in rs]), digits=2),
            "gittem calls per agent": fmt(mean([a.get("gittem_tools") for a in agents]), digits=1),
        }
        rows.append(row)
        t = total[arm]
        t["runs"].append(len(rs)); t["agents"].append(n_agents); t["first"].append(first_try); t["merged"].append(merged)
        t["conflicts"].append(conflicts); t["dups"].append(dups); t["tests"] += tests; t["tokens"] += tokens
    if not rows:
        print("no runs")
        return
    cols = list(rows[0])
    print("| " + " | ".join(cols) + " |")
    print("|" + "---|" * len(cols))
    for r in rows:
        print("| " + " | ".join(str(r[c]) for c in cols) + " |")
    print()
    print("| arm | runs | merged first try | conflicts at merge | runs with duplicates | tests pass | tokens per agent |")
    print("|---|---|---|---|---|---|---|")
    for arm, t in sorted(total.items()):
        print(f"| {arm} | {sum(t['runs'])} | {sum(t['first'])} of {sum(t['agents'])} | {sum(t['conflicts'])} | {sum(t['dups'])} | "
              f"{sum(t['tests'])} of {len(t['tests'])} | {fmt(mean(t['tokens']))} |")


if __name__ == "__main__":
    main()
