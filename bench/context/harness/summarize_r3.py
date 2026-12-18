"""Round 3 tables (Markdown) from results/r3/*.jsonl. Later rows win for the same key.

  python3 summarize_r3.py [results/r3] [data/r3]
B3 headlines use the sealed half only; the dev half is printed after it, for the record.
"""
import json, statistics, sys
from collections import defaultdict
from pathlib import Path

R = Path(sys.argv[1] if len(sys.argv) > 1 else "results/r3")
D = Path(sys.argv[2] if len(sys.argv) > 2 else "data/r3")
ORDER = ["plain", "gittem", "gittem+ids", "sgx", "codegraph", "cbm", "graphify", "gitnexus", "repowise", "gortex", "gortex+explore", "serena"]
LANGS = [("python", "Python"), ("go", "Go"), ("rust", "Rust"), ("tsjs", "TS/JS")]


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


def group(lang):
    return "tsjs" if lang in ("ts", "js") else lang


def b3():
    tasks = json.loads((D / "b3_tasks.json").read_text())
    want = {t["instance_id"]: t for t in tasks}
    last = {}
    for r in rows("b3.jsonl"):
        if r["instance_id"] in want:
            last[(r["arm"], r["instance_id"])] = r
    for split in ["sealed", "dev"]:
        ids = [t["instance_id"] for t in tasks if t["split"] == split]
        n_by = defaultdict(int)
        for i in ids:
            n_by[group(want[i]["lang"])] += 1
        print(f"\n**{split} half** ({len(ids)} tasks: " + ", ".join(f"{label} {n_by[k]}" for k, label in LANGS) + ")\n")
        print("Each cell: recall@10 / MRR over the tasks the arm answered; the last column counts tasks with an error or a timeout (scored 0).\n")
        print("| Arm | " + " | ".join(label for _, label in LANGS) + " | All: recall@5 | All: recall@10 | All: MRR | errors / timeouts |")
        print("|---|" + "---|" * (len(LANGS) + 4))
        for a in ORDER:
            rs = [last[(a, i)] for i in ids if (a, i) in last]
            if not rs:
                continue
            cells = []
            for k, _ in LANGS:
                g = [r for r in rs if group(r.get("lang") or want[r["instance_id"]]["lang"]) == k]
                cells.append(f"{statistics.mean(r['recall@10'] for r in g):.2f} / {statistics.mean(r['mrr'] for r in g):.2f} ({len(g)})" if g else "–")
            m = lambda key: statistics.mean(r[key] for r in rs)
            errs = sum(1 for r in rs if r.get("error") or r.get("update_error"))
            tos = sum(1 for r in rs if "Timeout" in (r.get("error") or "") + (r.get("update_error") or ""))
            missing = len(ids) - len(rs)
            print(f"| {a} | " + " | ".join(cells) + f" | {m('recall@5'):.2f} | {m('recall@10'):.2f} | {m('mrr'):.2f} | {errs} / {tos}"
                  + (f" ({missing} not run)" if missing else "") + " |")
        if split == "sealed":
            repos_ = []
            for t in tasks:
                if t["name"] not in repos_:
                    repos_.append(t["name"])
            print("\nSealed half, recall@10 per repository (tasks in brackets):\n")
            print("| Arm | " + " | ".join(f"{n} ({sum(1 for i in ids if want[i]['name'] == n)})" for n in repos_) + " |")
            print("|---|" + "---|" * len(repos_))
            for a in ORDER:
                cells = []
                for n in repos_:
                    g = [last[(a, i)] for i in ids if want[i]["name"] == n and (a, i) in last]
                    cells.append(f"{statistics.mean(r['recall@10'] for r in g):.2f}" if g else "–")
                if any(c != "–" for c in cells):
                    print(f"| {a} | " + " | ".join(cells) + " |")


def b1():
    last = {}
    for r in rows("b1.jsonl"):
        last[(r["repo"], r["arm"], r["metric"])] = r
    repos_ = []
    for k in last:
        if k[0] not in repos_:
            repos_.append(k[0])
    for repo in repos_:
        arms_ = [a for a in ORDER if any(k[0] == repo and k[1] == a for k in last)]
        print(f"\n**{repo}** @ {next(r['commit'][:12] for k, r in last.items() if k[0] == repo)}\n")
        print("| Arm | Full index (s) | Peak memory (MiB) | Index on disk (MiB) | Wired | Freshness (s) | How it updates |")
        print("|---|---|---|---|---|---|---|")
        for a in arms_:
            g = lambda m: last.get((repo, a, m), {})
            t = g("index_time_cold")
            note = (t.get("note") or "")
            tv = fmt(t.get("value"), 1)
            if not t.get("ok", True):
                tv += " (timeout)" if note.startswith("timeout") else (" (killed)" if note.startswith("killed") else " (failed)")
            if g("index_time_warm"):
                tv += f" (warm cache: {fmt(g('index_time_warm').get('value'), 2)})"
            fr = g("freshness")
            fv = (fmt(fr.get("value")) if fr.get("reflected", True) else "not reflected") if fr else "–"
            fs = g("freshness_settled")
            if fs:
                fv += f" (settled hub: {fmt(fs.get('value')) if fs.get('reflected') else 'not reflected'})"
            err = g("error").get("value")
            print(f"| {a} | {tv} | {fmt(g('peak_rss_cold').get('value'), 0)} | {fmt(g('index_size').get('value'), 1)} | "
                  f"{fmt(g('wired').get('value')) if g('wired') else '–'} | {fv} | {fr.get('how', '')}{(' ERROR ' + err[:80]) if err else ''} |")


def b1_overview():
    """One row per arm: the B3 repositories summed up, then each B1-only repository."""
    last = {}
    for r in rows("b1.jsonl"):
        last[(r["repo"], r["arm"], r["metric"])] = r
    big = ["kubernetes", "vscode", "home-assistant", "roslyn"]
    small = sorted({k[0] for k in last} - set(big))
    if not last:
        return
    print(f"\nB1 overview. The first three columns cover the {len(small)} B3 repositories: median full index time, the largest peak memory, "
          "and median save-to-fresh-answer (gittem: in brackets, with a hub that has finished starting). "
          "Then the full index time on each B1-only repository. *timeout* is no index within the limit.\n")
    present = [b for b in big if any(k[0] == b for k in last)]
    print("| Arm | Index, median (s) | Peak memory, max (MiB) | Freshness, median (s) |" + "".join(f" {b} index (s) |" for b in present))
    print("|---|---|---|---|" + "---|" * len(present))

    def med(xs):
        xs = [x for x in xs if x is not None]
        return statistics.median(xs) if xs else None

    def cell(repo, a):
        t = last.get((repo, a, "index_time_cold"))
        if not t:
            return "–"
        note = t.get("note") or ""
        if note.startswith("timeout"):
            return "timeout"
        if note.startswith("killed"):
            return "killed"
        if not t.get("ok", True):
            return "failed"
        return fmt(t.get("value"), 1)

    for a in ORDER:
        idx = [last[(r, a, "index_time_cold")].get("value") for r in small if (r, a, "index_time_cold") in last]
        if not idx:
            continue
        fails = sum(1 for r in small if (r, a, "index_time_cold") in last and not last[(r, a, "index_time_cold")].get("ok", True))
        mem = [last[(r, a, "peak_rss_cold")].get("value") for r in small if (r, a, "peak_rss_cold") in last]
        fr = [last[(r, a, "freshness")] for r in small if (r, a, "freshness") in last]
        frv = med([x.get("value") for x in fr if x.get("reflected")])
        missed = sum(1 for x in fr if not x.get("reflected"))
        fs = [last[(r, a, "freshness_settled")] for r in small if (r, a, "freshness_settled") in last]
        fcell = fmt(frv) + (f", not reflected on {missed} of {len(fr)}" if missed else "")
        if fs:
            fsm = sum(1 for x in fs if not x.get("reflected"))
            fcell += f" ({fmt(med([x.get('value') for x in fs if x.get('reflected')]))}" + (f", missed {fsm}" if fsm else "") + f", {len(fs)} repos)"
        icell = fmt(med(idx), 1) + (f", {fails} failed or timed out" if fails else "")
        print(f"| {a} | {icell} | {fmt(max([m for m in mem if m is not None], default=None), 0)} | {fcell} |" + "".join(f" {cell(b, a)} |" for b in present))


def b2():
    last = {}
    for r in rows("b2.jsonl"):
        last[(r["repo"], r["arm"], r["function"])] = r
    for repo in sorted({k[0] for k in last}):
        by = defaultdict(list)
        for (rp, a, _), r in last.items():
            if rp == repo:
                by[a].append(r)
        print(f"\n**{repo}**\n")
        print("| Arm | n functions | callers predicted | gold callers | precision (micro) | recall (micro) | file precision (mean) | file recall (mean) | errors |")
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


def b4():
    last = {}
    for r in rows("b4.jsonl"):
        last[(r["repo"], r["arm"], r["commit"])] = r
    for repo in sorted({k[0] for k in last}):
        by = defaultdict(list)
        for (rp, a, _), r in last.items():
            if rp == repo:
                by[a].append(r)
        total = max((r.get("suite_total") or 0) for rs in by.values() for r in rs)
        print(f"\n**{repo}**" + (f" ({total} test files)" if total else "") + "\n")
        print("| Arm | n commits | recall (mean) | commits with all changed tests found | test files predicted (median) | whole suite (said or selected) | precision vs changed tests (mean, where predicted) | errors |")
        print("|---|---|---|---|---|---|---|---|")
        for a in ORDER:
            rs = by.get(a)
            if not rs:
                continue
            pr = [r["precision"] for r in rs if r["precision"] is not None]
            whole = sum(1 for r in rs if r.get("full_suite") or (r.get("suite_total") and r["predicted"] >= r["suite_total"]))
            print(f"| {a} | {len(rs)} | {statistics.mean(r['recall'] for r in rs):.2f} | {sum(1 for r in rs if r['recall'] == 1)} | "
                  f"{statistics.median(r['predicted'] for r in rs):.0f} | {whole} | {fmt(statistics.mean(pr) if pr else None)} | {sum(1 for r in rs if r.get('error'))} |")


if __name__ == "__main__":
    for name, fn in [("B3", b3), ("B1 overview", b1_overview), ("B1 per repository", b1), ("B2", b2), ("B4", b4)]:
        print(f"\n### {name}")
        fn()
