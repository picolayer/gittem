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
    if feature == "build_caches":
        return {
            "tools": len(x.get("tools") or {}),
            "wrong": len(x.get("missing") or []) + len(x.get("extra") or []) + len(x.get("advice_wrong") or []),
            "answer_ms": x.get("ms"),
        }
    if feature == "setup":
        return {
            "planted": x.get("planted", 0),
            "reported": x.get("reported", 0),
            "alarms": len(x.get("own") or []),
            "wrong": len(x.get("wrong") or []) + len(x.get("extra") or []),
        }
    if feature == "ci":
        return {
            "workflows": x.get("workflows", 0),
            "findings": len(x.get("findings") or []),
            "false": len(x.get("false") or []),
            "planted": x.get("planted", 0),
            "of": x.get("of", 0),
            "extra": len(x.get("extra") or []),
            "answer_ms": x.get("ms"),
        }
    if feature == "env_import":
        return {
            "examples": x.get("examples", 0),
            "scripts": x.get("scripts", 0),
            "wrong": len(x.get("missed") or []) + len(x.get("false") or []) + len(x.get("crashed") or []),
            "answer_ms": x.get("ms"),
        }
    if feature == "dropped":
        return {
            "branches": x.get("branches", 0),
            "flagged": x.get("flagged", 0),
            "files": len(x.get("files") or []),
            "wrong": len(x.get("wrong") or []) + len(x.get("missed") or []),
            "answer_ms": x.get("ms"),
        }
    if feature == "rules":
        steps = x.get("steps") or {}
        return {
            "violations": x.get("violations", 0),
            "steps": len(steps),
            "right": sum(1 for ok in steps.values() if ok),
            "differ": len(x.get("differ") or []),
            "check_ms": x.get("ms"),
        }
    if feature == "code":
        return {
            "findings": x.get("findings", 0),
            "scan": x.get("scan") or 0,
            "differ": len(x.get("differ") or []),
            "without_ms": x.get("ms_without"),
            "check_ms": x.get("ms"),
            "scan_ms": x.get("scan_ms"),
        }
    if feature == "incidents":
        return {
            "right": x.get("right", 0),
            "of": x.get("of", 0),
            "shown": x.get("shown", 0),
            "opened": x.get("opened", 0),
            "answer_ms": x.get("ms"),
        }
    if feature == "notes":
        return {
            "told": x.get("told", 0),
            "asked": x.get("asked", 0),
            "silent": x.get("silent", 0),
            "quiet": x.get("quiet", 0),
            "answer_ms": x.get("ms"),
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
    "build_caches": ("Build caches of a repository's tools", [
        ("caches found", lambda s: f"{s['tools']}"),
        ("wrong", lambda s: f"{s['wrong']}"),
        ("answer time", lambda s: f"{s['answer_ms']} ms"),
    ]),
    "setup": ("Setup that has stopped working", [
        ("planted faults reported", lambda s: f"{s['reported']} of {s['planted']}"),
        ("found in the repositories themselves", lambda s: f"{s['alarms']}"),
        ("wrong", lambda s: f"{s['wrong']}"),
    ]),
    "rules": ("Rules switched on in old code", [
        ("old violations recorded", lambda s: f"{s['violations']:,}"),
        ("files counted differently from a scan", lambda s: f"{s['differ']}"),
        ("steps right (one more, one fewer, a typo, …)", lambda s: f"{s['right']} of {s['steps']}"),
        ("whole tree, median", lambda s: f"{s['check_ms']:g} ms"),
    ]),
    "code": ("Rules about the shape of code", [
        ("findings", lambda s: f"{s['findings']:,}"),
        ("`ast-grep scan`'s", lambda s: f"{s['scan']:,}"),
        ("differ", lambda s: f"{s['differ']}"),
        ("whole tree without the rules, median", lambda s: f"{s['without_ms']:g} ms"),
        ("with 13 rules, median", lambda s: f"{s['check_ms']:g} ms"),
        ("`ast-grep scan`, median", lambda s: f"{s['scan_ms']:g} ms"),
    ]),
    "incidents": ("Lessons from incidents", [
        ("write-ups handled right", lambda s: f"{s['right']} of {s['of']}"),
        ("shown once on opening the file", lambda s: f"{s['shown']} of {s['opened']}"),
        ("time to import, median", lambda s: f"{s['answer_ms']:g} ms"),
    ]),
    "notes": ("Notes on patterns, packages, variables and tables", [
        ("told on opening a file it applies to", lambda s: f"{s['told']} of {s['asked']}"),
        ("silent on other files", lambda s: f"{s['silent']} of {s['quiet']}"),
        ("time to add one, median", lambda s: f"{s['answer_ms']:g} ms"),
    ]),
    "ci": ("Gaps in CI", [
        ("workflows read", lambda s: f"{s['workflows']}"),
        ("findings, all read by hand", lambda s: f"{s['findings']} ({s['false']} false)"),
        ("planted gaps found", lambda s: f"{s['planted']} of {s['of']}"),
        ("other findings from planting", lambda s: f"{s['extra']}"),
        ("time to answer, median", lambda s: f"{s['answer_ms']:g} ms"),
    ]),
    "env_import": ("Secrets policy from scripts and examples", [
        ("example env files read", lambda s: f"{s['examples']}"),
        ("scripts read", lambda s: f"{s['scripts']}"),
        ("missed, false or crashed", lambda s: f"{s['wrong']}"),
        ("time to answer, median", lambda s: f"{s['answer_ms']:g} ms"),
    ]),
    "dropped": ("Changes a merge would drop", [
        ("merged branches judged", lambda s: f"{s['branches']}"),
        ("asked about", lambda s: f"{s['flagged']} ({pct(s['flagged'], s['branches']):g}%)"),
        ("wrong or missed files", lambda s: f"{s['wrong']}"),
        ("time to answer, median", lambda s: f"{s['answer_ms']:g} ms"),
    ]),
}
# Numbers that are times or sizes take the median across repositories; the rest are summed.
MEDIAN = {"without_ms", "scan_ms", "detect_pct", "flag_s", "index_ms", "session_start_ms", "after_edit_p50_ms", "rss_mb", "hook_ms", "build_ms", "answer_s", "check_ms", "answer_ms"}


# The line each feature gets on the page: what it measures, its value from a run's numbers, how to
# print it, and the top of the axis (None: the largest value). Rates, medians and the first runs'
# repositories, so a run that adds repositories doesn't bend the line by itself.
CHARTS = {
    "breaks": ("Removals detected, median repository (higher is better)", lambda s: s["detect_pct"], "{:g}%", 100),
    "latency": ("Slowest answer after an edit (lower is better)", lambda s: s["after_edit_max_ms_max"], "{:g} ms", None),
    "references": ("Time to answer, median (lower is better)", lambda s: s["answer_s"], "{:g} s", None),
    "routes": ("Routes found in the first {base} repositories (higher is better)", lambda s: s["base"]["routes"], "{:g}", None),
    "deploys": ("Time to answer, median (lower is better)", lambda s: s["answer_s"], "{:g} s", None),
    "effects": ("Possible misses per 1,000 commands (lower is better)",
                lambda s: round(1000 * s["possible_misses"] / s["commands"], 1), "{:g}", None),
    "resources": ("Possible mistakes per 1,000 commands (lower is better)",
                  lambda s: round(1000 * (s["possible_misses"] + s["possible_false_alarms"]) / s["commands"], 1), "{:g}", None),
    "own_checks": ("Checks found in the first {base} repositories (higher is better)", lambda s: s["base"]["found"], "{:g}", None),
    "build_caches": ("Caches read wrong (lower is better)", lambda s: s["wrong"], "{:g}", None),
    "setup": ("Planted faults reported (higher is better)", lambda s: pct(s["reported"], s["planted"]), "{:g}%", 100),
    "ci": ("Planted gaps in CI found", lambda s: pct(s["planted"], s["of"]), "{:g}%", 100),
    "env_import": ("Variables missed, false proposals and crashes (none is right)", lambda s: s["wrong"], "{:g}", 10),
    "dropped": ("Merged branches asked about (a few is right)", lambda s: pct(s["flagged"], s["branches"]), "{:g}%", 10),
    "code": ("Findings the same as ast-grep's (higher is better)", lambda s: pct(s["scan"] - s["differ"], s["scan"]), "{:g}%", 100),
    "incidents": ("Write-ups handled right (higher is better)", lambda s: pct(s["right"], s["of"]), "{:g}%", 100),
    "notes": ("Files told the notes that apply to them (higher is better)", lambda s: pct(s["told"], s["asked"]), "{:g}%", 100),
    "rules": ("Steps right (higher is better)", lambda s: pct(s["right"], s["steps"]), "{:g}%", 100),
}
# Runs over fewer repositories than this were trials of the harness: not drawn.
CHART_MIN_REPOS = 5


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


def runs(rows, feature):
    """Per run: like days(), each repository's latest row up to that run, aggregated."""
    mine = [r for r in rows if r["feature"] == feature]
    out, latest, base = [], {}, None
    for stamp in sorted({r["stamp"] for r in mine}):
        latest.update({r["repo"]: r for r in mine if r["stamp"] == stamp})
        if len(latest) < CHART_MIN_REPOS:
            continue
        base = base or set(latest)
        s = aggregate(list(latest.values()))
        s["base"] = aggregate([r for repo, r in latest.items() if repo in base])
        out.append((stamp, s))
    return out


def chart(rows, feature):
    """A line over the feature's runs, as a figure that needs no script. The SVG stretches to the
    page's width and the text around it is HTML, so labels keep their size on a phone."""
    e = html.escape
    title, value, fmt, top = CHARTS[feature]
    pts = []
    for stamp, s in runs(rows, feature):
        try:
            v = value(s)
        except (KeyError, TypeError, ZeroDivisionError):
            continue
        if v is not None:
            pts.append((stamp, s["n"], v))
    if len(pts) < 2:
        return []
    title = title.replace("{base}", str(runs(rows, feature)[0][1]["base"]["n"]))
    top = top or max(v for _, _, v in pts) or 1
    # Runs are evenly spaced: they come in bursts, so a time axis would pile them up.
    xs = [round(1000 * (i + 0.5) / len(pts), 1) for i in range(len(pts))]
    ys = [round(100 - 100 * v / top, 1) for _, _, v in pts]
    first, last = fmt.format(pts[0][2]), fmt.format(pts[-1][2])
    grown = [i for i in range(1, len(pts)) if pts[i][1] != pts[i - 1][1]]
    L = ['      <figure class="line">',
         f'        <figcaption>{e(title)} <b>{e(first)} → {e(last)}</b></figcaption>',
         f'        <div class="plot"><span class="y">{e(fmt.format(top))}</span><span class="y0">0</span>',
         f'          <svg viewBox="0 0 1000 100" preserveAspectRatio="none" role="img" aria-label="{e(title)}: {e(first)} in the first of {len(pts)} runs, {e(last)} in the latest">',
         '            <path class="g" d="M0 0H1000M0 50H1000M0 100H1000"/>']
    for i in grown:
        x = round((xs[i] + xs[i - 1]) / 2, 1)
        L.append(f'            <path class="more" d="M{x} 0V100"/>')
    L.append('            <path class="l" d="M' + "L".join(f"{x} {y}" for x, y in zip(xs, ys)) + '"/>')
    L.append('            <path class="p" d="' + "".join(f"M{x} {y}h0" for x, y in zip(xs, ys)) + '"/>')
    w = round(1000 / len(pts), 1)
    for (stamp, n, v), x in zip(pts, xs):
        L.append(f'            <rect class="hit" x="{round(x - w / 2, 1)}" y="0" width="{w}" height="100" '
                 f'data-label="{stamp[:10]}" data-tip="{e(fmt.format(v))} on {n} repositories"/>')
    more = f' · dashed: from {pts[grown[-1] - 1][1]} to {pts[grown[-1]][1]} repositories' if grown else ""
    L += ['          </svg></div>',
          f'        <div class="x"><span>{pts[0][0][:10]}</span><span>{len(pts)} runs{more}</span><span>{pts[-1][0][:10]}</span></div>',
          '      </figure>']
    return L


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
             'on pinned public repositories, run by run: how fast each feature answers and how much it finds. A point carries each repository\'s '
             'latest result forward, so a run of three repositories still counts the others. The raw rows are '
             '<a href="https://github.com/picolayer/gittem/blob/main/bench/features/history.jsonl">history.jsonl</a>.</p>']
    for feature, (title, cols) in VIEWS.items():
        ds = days(rows, feature)
        if not ds:
            continue
        cols = columns(feature, ds)
        parts += [f'      <h3>{e(title)}</h3>', *chart(rows, feature),
                  '      <details><summary>By day</summary>', '      <div class="scroll">', '        <table>',
                  '          <thead><tr><th scope="col">Day</th><th scope="col">gm</th><th scope="col" class="n">Repos</th>'
                  + "".join(f'<th scope="col" class="n">{e(c)}</th>' for c, _ in cols) + '</tr></thead>', '          <tbody>']
        for day, commits, s, repos in ds:
            gm = ", ".join(commits[-2:])
            parts.append(f'            <tr data-tip="{e(", ".join(repos))}" tabindex="0"><th scope="row" class="nowrap">{day}</th><td><code>{e(gm)}</code></td>'
                         f'<td class="n">{s["n"]}</td>' + "".join(f'<td class="n">{e(show(fn, s))}</td>' for _, fn in cols) + '</tr>')
        parts += ['          </tbody>', '        </table>', '      </div>', '      </details>']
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
