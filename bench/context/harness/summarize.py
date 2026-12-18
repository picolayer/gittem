"""Print the result tables (Markdown) from results/*.jsonl. Later rows win for the same key."""
import json, statistics, sys
from collections import defaultdict
from pathlib import Path

R = Path(sys.argv[1] if len(sys.argv) > 1 else "results")
ORDER = ["plain", "gittem", "gittem+ids", "sgx", "codegraph", "cbm", "graphify", "gitnexus", "repowise", "gortex", "gortex+explore", "serena"]


def rows(name):
    f = R / name
    return [json.loads(l) for l in f.read_text().splitlines() if l.strip()] if f.exists() else []


def fmt(v, nd=2):
    if v is None:
        return "–"
    if isinstance(v, bool):
        return "yes" if v else "NO"
    if isinstance(v, float):
        return f"{v:.{nd}f}"
    return str(v)


def b1():
    last = {}
    for r in rows("b1.jsonl"):
        last[(r["repo"], r["arm"], r["metric"])] = r
    for repo in ["pytest", "caddy", "django"]:
        arms_ = [a for a in ORDER if any(k[0] == repo and k[1] == a for k in last)]
        if not arms_:
            continue
        print(f"\n**{repo}** @ {next(r['commit'][:12] for k, r in last.items() if k[0] == repo)}\n")
        print("| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |")
        print("|---|---|---|---|---|---|---|")
        for a in arms_:
            g = lambda m: last.get((repo, a, m), {})
            t = g("index_time_cold")
            tv = fmt(t.get("value"), 1) + ("" if t.get("ok", True) else " (failed)")
            if g("index_time_warm"):
                tv += f" (warm cache: {fmt(g('index_time_warm').get('value'), 2)})"
            fr = g("freshness")
            fv = fmt(fr.get("value")) if fr.get("reflected", True) else "not reflected"
            how = fr.get("how", "")
            err = g("error").get("value")
            print(f"| {a} | {tv} | {fmt(g('peak_rss_cold').get('value'), 0)} | {fmt(g('index_size').get('value'), 1)} | "
                  f"{fmt(g('wired').get('value'))} | {fv} | {how}{(' ERROR ' + err[:80]) if err else ''} |")


def b6():
    last = {}
    for r in rows("b6.jsonl"):
        last[(r["arm"], r.get("hook"))] = r
    print("\n| Arm | Hook (event:tool) | p50 (ms) | p95 (ms) | Output bytes (mean / max) | Non-empty of N | Exit codes |")
    print("|---|---|---|---|---|---|---|")
    for a in ORDER:
        for (arm, hook), r in last.items():
            if arm != a:
                continue
            if r.get("metric") == "error":
                print(f"| {a} | – | error: {r.get('value', '')[:80]} | | | | |")
                continue
            print(f"| {a} | {hook} | {fmt(r['p50_ms'], 0)} | {fmt(r['p95_ms'], 0)} | {r['mean_out_bytes']} / {r['max_out_bytes']} | "
                  f"{r['nonempty']}/{r['n']} | {r['exit_codes']} |")


def b3():
    last = {}
    for r in rows("b3.jsonl"):
        last[(r["arm"], r["instance_id"])] = r
    by = defaultdict(list)
    for (a, _), r in last.items():
        by[(a, r["repo"])].append(r)
        by[(a, "all")].append(r)
    print("\nCatch-up is the index update after each checkout (median s, contended; gortex's excludes `track --wait`).\n")
    print("| Arm | Repo | n | recall@5 | recall@10 | precision@5 | MRR | files returned (median) | catch-up (s) | errors |")
    print("|---|---|---|---|---|---|---|---|---|---|")
    for scope in ["all", "django", "pytest"]:
        for a in ORDER:
            rs = by.get((a, scope))
            if not rs:
                continue
            m = lambda k: statistics.mean(r[k] for r in rs)
            errs = sum(1 for r in rs if r.get("error"))
            us = [r["update_s"] for r in rs if r.get("update_s") is not None]
            upd = f"{statistics.median(us):.1f}" if us else "–"
            print(f"| {a} | {scope} | {len(rs)} | {m('recall@5'):.2f} | {m('recall@10'):.2f} | {m('precision@5'):.2f} | {m('mrr'):.2f} | "
                  f"{statistics.median(r['returned'] for r in rs):.0f} | {upd} | {errs} |")
    # The same tasks for every arm: those that every arm finished.
    arms_ = [a for a in ORDER if by.get((a, "all"))]
    common = set.intersection(*[{r["instance_id"] for r in by[(a, "all")]} for a in arms_]) if arms_ else set()
    if common and any(len(by[(a, "all")]) != len(common) for a in arms_):
        print(f"\nOn the {len(common)} tasks every arm finished ({sum(1 for i in common if i.startswith('django'))} django, "
              f"{sum(1 for i in common if i.startswith('pytest'))} pytest):\n")
        print("| Arm | n | recall@5 | recall@10 | precision@5 | MRR |")
        print("|---|---|---|---|---|---|")
        for a in arms_:
            rs = [r for r in by[(a, "all")] if r["instance_id"] in common]
            m = lambda k: statistics.mean(r[k] for r in rs)
            print(f"| {a} | {len(rs)} | {m('recall@5'):.2f} | {m('recall@10'):.2f} | {m('precision@5'):.2f} | {m('mrr'):.2f} |")


def b2():
    last = {}
    for r in rows("b2.jsonl"):
        last[(r["arm"], r["function"])] = r
    by = defaultdict(list)
    for (a, _), r in last.items():
        by[a].append(r)
    print("\n| Arm | n functions | callers predicted | gold callers | precision (micro) | recall (micro) | file precision (mean) | file recall (mean) | errors |")
    print("|---|---|---|---|---|---|---|---|---|")
    for a in ORDER:
        rs = by.get(a)
        if not rs:
            continue
        tp, pr, gd = sum(r["tp"] for r in rs), sum(r["pred"] for r in rs), sum(r["gold"] for r in rs)
        fp = [r["file_precision"] for r in rs if r["file_precision"] is not None]
        fr = [r["file_recall"] for r in rs if r["file_recall"] is not None]
        print(f"| {a} | {len(rs)} | {pr} | {gd} | {fmt(tp / pr if pr else None)} | {fmt(tp / gd if gd else None)} | "
              f"{fmt(statistics.mean(fp) if fp else None)} | {fmt(statistics.mean(fr) if fr else None)} | {sum(1 for r in rs if r.get('error'))} |")


def b5():
    rs = rows("b5.jsonl")
    if not rs:
        return
    print(f"\nsgx, django {rs[0]['old'][:9]} (2026-06-16) -> {rs[0]['new'][:9]} (2026-12-16), n={len(rs)} notes\n")
    print("| # | Truth (git + Python ast) | Anchor at the old commit | sgx `notes` | sgx `reanchor --dry-run` | Verdict |")
    print("|---|---|---|---|---|---|")
    tally = defaultdict(int)
    for r in rs:
        to = (r.get("sgx_reanchor") or "")
        tgt = to.split(" (")[0].split("@")[0]
        how = to[len(to.split(" (")[0]):].strip(" ()")
        k, st, where = r["truth"], r["sgx_state"], r.get("truth_where") or ""
        if k == "unchanged":
            v = "right" if st == "current" else "false alarm"
        elif k == "cosmetic":
            v = "flagged a comment/format-only change" if st == "changed" else "right (ignored text-only change)"
        elif k == "body_changed":
            v = "right" if st == "changed" else "missed"
        elif k == "moved":
            v = "right: flagged and followed" if tgt == where else ("flagged, followed elsewhere" if tgt else "flagged, not followed")
        else:
            v = "right: orphaned" if st == "missing" and not tgt else (f"re-anchored by {how} (truth: no same-body match)" if tgt else "wrong")
        tally[v.split(":")[0].split(" (")[0]] += 1
        print(f"| {r['note']} | {k} | `{r['anchor']}` | {st} | {('`' + tgt + '` (' + how + ')') if tgt else '–'} | {v} |")
    print("\n" + ", ".join(f"{k}: {n}" for k, n in sorted(tally.items())))


def b4():
    last = {}
    for r in rows("b4.jsonl"):
        last[(r["arm"], r["commit"])] = r
    by = defaultdict(list)
    for (a, _), r in last.items():
        by[a].append(r)
    print("\npytest has 106 test files (`testing/**/test_*.py`).\n")
    print("| Arm | n commits | recall (mean) | commits with all changed tests found | test files predicted (median) | commits selecting all 106 | precision vs changed tests (mean, where predicted) | errors |")
    print("|---|---|---|---|---|---|---|---|")
    for a in ORDER:
        rs = by.get(a)
        if not rs:
            continue
        pr = [r["precision"] for r in rs if r["precision"] is not None]
        print(f"| {a} | {len(rs)} | {statistics.mean(r['recall'] for r in rs):.2f} | {sum(1 for r in rs if r['recall'] == 1)} | "
              f"{statistics.median(r['predicted'] for r in rs):.0f} | {sum(1 for r in rs if r['predicted'] >= 106)} | {fmt(statistics.mean(pr) if pr else None)} | {sum(1 for r in rs if r.get('error'))} |")


if __name__ == "__main__":
    for name, fn in [("B1", b1), ("B6", b6), ("B3", b3), ("B2", b2), ("B4", b4), ("B5", b5)]:
        print(f"\n### {name}")
        fn()
