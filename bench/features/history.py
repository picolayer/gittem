#!/usr/bin/env python3
"""How well each feature works, over time.

`run.py` writes one JSON file per run to `results/`, which isn't committed. This script folds
those runs into `history.jsonl`, which is: one line per run, feature and repository, with the gm
commit it measured and a few headline numbers, both how fast and how useful (what it found, what
it missed). From that file it writes `HISTORY.md` and the "Over time" section of the benchmarks
page (site/benchmarks/index.html, between the `feature-history` markers).

    python3 bench/features/history.py            # fold new results in, rewrite both views
    python3 bench/features/history.py --check    # fail if a view is out of date (no writes)

A day's row for a feature carries each repository's latest value up to that day forward, so a run
of three repositories doesn't read as the other fourteen disappearing. Each row says how many
repositories it covers.
"""

import argparse
import datetime
import html
import json
import statistics
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
RESULTS = HERE / "results"
HISTORY = HERE / "history.jsonl"
MD = HERE / "HISTORY.md"
SITE = ROOT / "site" / "benchmarks" / "index.html"
START, END = "<!-- feature-history:start -->", "<!-- feature-history:end -->"


def med(xs):
    xs = [x for x in xs if x is not None]
    return round(statistics.median(xs), 2) if xs else None


def headline(feature, x):
    """The numbers one result row contributes, by feature. Counts are summed across repositories
    and times are medians (see AGG)."""
    if feature == "breaks":
        rec = x.get("recognition") or []
        e = x.get("e2e") or {}
        return {
            "detect_pct": pct(sum(r.get("detected", 0) for r in rec), sum(r.get("symbols", 0) for r in rec)),
            "symbols": sum(r.get("symbols", 0) for r in rec),
            "detected": sum(r.get("detected", 0) for r in rec),
            "flagged": 1 if e.get("flagged") else 0,
            "untracked_flagged": 1 if e.get("untracked_flagged") else 0,
            "flag_s": e.get("seconds"),
        }
    if feature == "latency":
        return {
            "index_ms": (x.get("index") or {}).get("ms"),
            "files": (x.get("index") or {}).get("files"),
            "session_start_ms": x.get("session_start_ms"),
            "after_edit_p50_ms": (x.get("edited_first_ms") or {}).get("p50"),
            "after_edit_max_ms": (x.get("edited_first_ms") or {}).get("max"),
            "rss_mb": x.get("rss_mb_after") or x.get("rss_mb"),
            "within_budget": 1 if x.get("pass") else 0,
        }
    if feature == "effects":
        return {
            "commands": x.get("commands", 0),
            "flagged": x.get("flagged_commands", 0),
            "possible_misses": len(x.get("possible_misses") or []),
            "possible_false_alarms": len(x.get("possible_false_alarms") or []),
        }
    if feature == "resources":
        return {
            "commands": x.get("commands", 0),
            "needing": x.get("needing", 0),
            "possible_misses": len(x.get("possible_misses") or []),
            "possible_false_alarms": len(x.get("possible_false_alarms") or []),
            "hook_ms": (x.get("hook_ms_none") or {}).get("p50"),
        }
    if feature == "routes":
        return {
            "routes": x.get("routes", 0),
            "misplaced": len(x.get("misplaced") or []),
            "known": 0 if x.get("known") is None else 1,
            "known_found": 1 if x.get("known_found") else 0,
            "build_ms": x.get("build_ms"),
        }
    if feature == "references":
        calls = x.get("calls") or []
        return {
            "calls": len(calls),
            "matched": sum(1 for c in calls if c.get("ok")),
            "answer_s": x.get("p50_s"),
        }
    if feature == "own_checks":
        return {
            "found": len(x.get("found") or []),
            "parsed": x.get("parsed", 0),
            "run": x.get("run", 0),
            "parse_errors": x.get("parse_errors", 0),
        }
    if feature == "deploys":
        rows = x.get("rows") or []
        return {
            "edits": len(rows),
            "listed": sum(1 for r in rows if r.get("listed") and not r.get("others_changed")),
            "answer_s": med([r.get("secs") for r in rows]),
        }
    if feature == "forge":
        return {"pulls_read": len(x.get("ready") or []), "error": 1 if x.get("forge_error") else 0}
    return {}


# How to show each feature: its title, the headline columns (label, how to compute it from the
# summed or median numbers), and whether larger is better for the first one.
def pct(a, b):
    return None if not b else round(100 * a / b, 1)


VIEWS = {
    "breaks": ("Work that breaks other work", [
        ("removals detected (median repo)", lambda s: f"{s['detect_pct']}%"),
        ("flagged in both worktrees", lambda s: f"{s['flagged']} of {s['n']}"),
        ("untracked use flagged", lambda s: f"{s['untracked_flagged']} of {s['n']}"),
        ("flagged after", lambda s: f"{s['flag_s']} s"),
    ]),
    "latency": ("Hooks and index speed", [
        ("after-edit answer (median p50)", lambda s: f"{s['after_edit_p50_ms']} ms"),
        ("slowest after-edit", lambda s: f"{s['after_edit_max_ms_max']} ms"),
        ("session start", lambda s: f"{s['session_start_ms']} ms"),
        ("cold index", lambda s: f"{s['index_ms']} ms"),
        ("within budget", lambda s: f"{s['within_budget']} of {s['n']}"),
    ]),
    "references": ("Every use of a name", [
        ("answers matching the scan", lambda s: f"{s['matched']} of {s['calls']}"),
        ("answer time", lambda s: f"{s['answer_s']} s"),
    ]),
    "routes": ("HTTP routes read", [
        ("routes found", lambda s: f"{s['routes']}"),
        ("known routes found", lambda s: f"{s['known_found']} of {s['known']}"),
        ("from tests or examples", lambda s: f"{s['misplaced']}"),
    ]),
    "deploys": ("What a change deploys", [
        ("edits listed right", lambda s: f"{s['listed']} of {s['edits']}"),
        ("answer time", lambda s: f"{s['answer_s']} s"),
    ]),
    "effects": ("Effects outside the checkout", [
        ("flagged", lambda s: f"{s['flagged']}"),
        ("commands read", lambda s: f"{s['commands']}"),
        ("to review: unflagged that look lasting", lambda s: f"{s['possible_misses']}"),
        ("to review: flagged that look local", lambda s: f"{s['possible_false_alarms']}"),
    ]),
    "resources": ("Resources on demand", [
        ("commands needing Docker", lambda s: f"{s['needing']}"),
        ("to review: possible misses", lambda s: f"{s['possible_misses']}"),
        ("to review: possible false alarms", lambda s: f"{s['possible_false_alarms']}"),
        ("hook time", lambda s: f"{s['hook_ms']} ms"),
    ]),
    "own_checks": ("The repository's own checks", [
        ("checks found", lambda s: f"{s['found']}"),
        ("drafts parsed", lambda s: f"{s['parsed']}"),
        ("parse errors", lambda s: f"{s['parse_errors']}"),
    ]),
}
# Numbers that are times or sizes take the median across repositories; the rest are summed.
MEDIAN = {"detect_pct", "flag_s", "index_ms", "session_start_ms", "after_edit_p50_ms", "rss_mb", "hook_ms", "build_ms", "answer_s"}


def stamp_time(stamp):
    for fmt in ("%Y-%m-%d-%H%M%S", "%Y-%m-%d-%H%M"):
        try:
            return datetime.datetime.strptime(stamp, fmt)
        except ValueError:
            pass
    return None


def commit_at(stamp):
    """For a run that didn't record its gm commit: the last commit on HEAD's history before it."""
    t = stamp_time(stamp)
    if not t:
        return None
    out = subprocess.run(["git", "-C", str(ROOT), "log", "-1", "--format=%h", f"--before={t.isoformat()}"],
                         capture_output=True, text=True).stdout.strip()
    return out or None


def load_history():
    if not HISTORY.exists():
        return []
    return [json.loads(line) for line in HISTORY.read_text().splitlines() if line.strip()]


def fold(rows):
    have = {(r["stamp"], r["feature"], r["repo"]) for r in rows}
    added = 0
    for f in sorted(RESULTS.glob("*.json")):
        try:
            d = json.loads(f.read_text())
        except (OSError, json.JSONDecodeError):
            continue
        stamp = d.get("stamp") or f.stem
        commit, approx = d.get("gm_commit"), False
        if not commit:
            commit, approx = commit_at(stamp), True
        for feature in VIEWS.keys() | {"forge"}:
            for x in d.get(feature) or []:
                if not x or (stamp, feature, x["repo"]) in have:
                    continue
                row = {"stamp": stamp, "gm_commit": commit, "feature": feature, "repo": x["repo"],
                       "pass": x.get("pass"), "metrics": headline(feature, x)}
                if approx:
                    row["gm_commit_from_date"] = True
                rows.append(row)
                have.add((stamp, feature, x["repo"]))
                added += 1
    rows.sort(key=lambda r: (r["stamp"], r["feature"], r["repo"]))
    return added


def days(rows, feature):
    """Per day: each repository's latest row up to the end of that day, aggregated."""
    mine = [r for r in rows if r["feature"] == feature]
    out = []
    latest = {}
    base = None
    for day in sorted({r["stamp"][:10] for r in mine}):
        commits = []
        for r in mine:
            if r["stamp"][:10] == day:
                latest[r["repo"]] = r
                if r.get("gm_commit"):
                    commits.append(r["gm_commit"])
        if base is None:
            base = set(latest)
        s = aggregate(list(latest.values()))
        # The same repositories as the first day, so a day that adds repositories compares like with like.
        s["base"] = aggregate([r for repo, r in latest.items() if repo in base])
        out.append((day, list(dict.fromkeys(commits)), s, sorted(latest)))
    return out


def aggregate(cur):
    s = {"n": len(cur)}
    keys = {k for r in cur for k in r["metrics"]}
    for k in keys:
        vals = [r["metrics"].get(k) for r in cur]
        s[k] = med(vals) if k in MEDIAN else sum(v or 0 for v in vals)
    s["after_edit_max_ms_max"] = max((r["metrics"].get("after_edit_max_ms") or 0 for r in cur), default=0)
    return s


def show(fn, s):
    try:
        v = fn(s)
    except (KeyError, TypeError, ZeroDivisionError):
        return "–"
    return "–" if "None" in v else v


def per_repo(rows, feature):
    """Each repository's first and latest value of the feature's first column, with the days."""
    _, cols = VIEWS[feature]
    label, fn = cols[0]
    first, last = {}, {}
    for r in rows:
        if r["feature"] != feature:
            continue
        one = dict(r["metrics"], n=1, after_edit_max_ms_max=r["metrics"].get("after_edit_max_ms"))
        first.setdefault(r["repo"], (r["stamp"][:10], show(fn, one)))
        last[r["repo"]] = (r["stamp"][:10], show(fn, one), r.get("pass"))
    return label, [(repo, first[repo], last[repo]) for repo in sorted(last)]


def columns(feature, ds):
    """The view's columns, with its first again over the first day's repositories when later days add some."""
    _, cols = VIEWS[feature]
    n0 = ds[0][2]["n"]
    if all(s["n"] == n0 for _, _, s, _ in ds):
        return cols
    label, fn = cols[0]
    return [cols[0], (f"same {n0} repos", lambda s, fn=fn: fn(s["base"])), *cols[1:]]


def markdown(rows):
    L = ["# Features over time", "",
         "Made by `history.py` from `history.jsonl`: don't edit by hand. Each day's row carries every repository's latest "
         "result up to that day; `repos` says how many it covers. Commits marked `~` are dated, not recorded by the run.", ""]
    for feature, (title, cols) in VIEWS.items():
        ds = days(rows, feature)
        if not ds:
            continue
        cols = columns(feature, ds)
        L += [f"## {title} (`{feature}`)", "",
              "| day | gm | repos | " + " | ".join(c for c, _ in cols) + " |",
              "|---|---|---|" + "---|" * len(cols)]
        for day, commits, s, _ in ds:
            approx = any(r.get("gm_commit_from_date") for r in rows if r["feature"] == feature and r["stamp"][:10] == day)
            gm = ", ".join(f"`{c}`" for c in commits[-3:]) + (" ~" if approx else "")
            L.append(f"| {day} | {gm} | {s['n']} | " + " | ".join(show(fn, s) for _, fn in cols) + " |")
        L.append("")
        label, reps = per_repo(rows, feature)
        L += [f"| repository | {label}: first | latest | check |", "|---|---|---|---|"]
        for repo, (d0, v0), (d1, v1, ok) in reps:
            L.append(f"| {repo} | {v0} ({d0}) | {v1} ({d1}) | {'pass' if ok else 'fail' if ok is False else '–'} |")
        L.append("")
    return "\n".join(L)


def site_section(rows):
    e = html.escape
    parts = [START,
             '    <section id="over-time">',
             '      <div class="label">over time</div>',
             '      <h2>How each feature improved</h2>',
             '      <p class="what">Every run of <a href="https://github.com/picolayer/gittem/tree/main/bench/features">bench/features</a> '
             'on pinned public repositories, by day: how fast each feature answers and how much it finds. A day carries each repository\'s '
             'latest result forward, and says how many repositories it covers. The raw rows are '
             '<a href="https://github.com/picolayer/gittem/blob/main/bench/features/history.jsonl">history.jsonl</a>.</p>']
    for feature, (title, cols) in VIEWS.items():
        ds = days(rows, feature)
        if not ds:
            continue
        cols = columns(feature, ds)
        parts += [f'      <h3>{e(title)}</h3>', '      <div class="scroll">', '        <table>',
                  '          <thead><tr><th scope="col">Day</th><th scope="col">gm</th><th scope="col" class="n">Repos</th>'
                  + "".join(f'<th scope="col" class="n">{e(c)}</th>' for c, _ in cols) + '</tr></thead>', '          <tbody>']
        for day, commits, s, repos in ds:
            gm = ", ".join(commits[-2:])
            parts.append(f'            <tr data-tip="{e(", ".join(repos))}" tabindex="0"><th scope="row" class="nowrap">{day}</th><td><code>{e(gm)}</code></td>'
                         f'<td class="n">{s["n"]}</td>' + "".join(f'<td class="n">{e(show(fn, s))}</td>' for _, fn in cols) + '</tr>')
        parts += ['          </tbody>', '        </table>', '      </div>']
        label, reps = per_repo(rows, feature)
        parts += ['      <details><summary>By repository</summary>', '      <div class="scroll">', '        <table>',
                  f'          <thead><tr><th scope="col">Repository</th><th scope="col" class="n">{e(label)}: first</th>'
                  '<th scope="col" class="n">latest</th><th scope="col">check</th></tr></thead>', '          <tbody>']
        for repo, (d0, v0), (d1, v1, ok) in reps:
            parts.append(f'            <tr><th scope="row">{e(repo)}</th><td class="n">{e(v0)} <small>{d0}</small></td>'
                         f'<td class="n">{e(v1)} <small>{d1}</small></td><td>{"pass" if ok else "fail" if ok is False else "–"}</td></tr>')
        parts += ['          </tbody>', '        </table>', '      </div>', '      </details>']
    parts += ['      <p class="rerun">Rerun: <code>python3 bench/features/run.py</code>, then <code>python3 bench/features/history.py</code>.</p>',
              '    </section>', END]
    return "\n".join(parts)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--check", action="store_true", help="fail if HISTORY.md or the page is out of date; write nothing")
    args = ap.parse_args()
    rows = load_history()
    added = 0 if args.check else fold(rows)
    md = markdown(rows) + "\n"
    page = SITE.read_text()
    section = site_section(rows)
    if START in page:
        new_page = page[:page.index(START)] + section + page[page.index(END) + len(END):]
    else:
        anchor = '    <section id="private">'
        new_page = page.replace(anchor, section + "\n\n" + anchor, 1)
    if args.check:
        stale = [p for p, want in ((MD, md), (SITE, new_page)) if not p.exists() or p.read_text() != want]
        if stale:
            sys.exit("out of date: " + ", ".join(str(p.relative_to(ROOT)) for p in stale) + " (run bench/features/history.py)")
        return
    HISTORY.write_text("".join(json.dumps(r, sort_keys=True) + "\n" for r in rows))
    MD.write_text(md)
    SITE.write_text(new_page)
    print(f"{added} new row(s); {len(rows)} in history.jsonl")


if __name__ == "__main__":
    main()
