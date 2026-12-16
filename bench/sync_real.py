#!/usr/bin/env python3
"""Measure project sync to a node on a real repo: first sync, no-change sync, one-file edit,
and add + delete (checking the node's tree matches the hub's afterwards).

The repo is edited, so point it at a throwaway copy, never at a working checkout:

    git -C ~/src/big ls-files -z | rsync -a --from0 --files-from=- ~/src/big/ /tmp/big-copy/
    python3 bench/sync_real.py --gm target/release/gm --repo /tmp/big-copy --out result.json
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from run import Hub, free_port  # noqa: E402

SKIP = {"node_modules", "target", "dist", "build", ".git", "vendor", "__pycache__", ".venv", "venv"}


def tree(root: Path) -> dict[str, str]:
    """path -> sha1 of every file the hub syncs (same skip rules, no gitignore: copy has none)."""
    out = {}
    for d, dirs, files in os.walk(root):
        dirs[:] = [x for x in dirs if x not in SKIP]
        for f in files:
            p = Path(d) / f
            if p.is_symlink() or not p.is_file() or p.stat().st_size > 20_000_000:
                continue
            out[str(p.relative_to(root))] = hashlib.sha1(p.read_bytes()).hexdigest()
    return out


def sync_line(r: dict) -> str:
    return next((l for l in r.get("logs", []) if l.startswith("snapshot ready")), "")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--gm", required=True)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--out")
    a = ap.parse_args()
    repo = Path(a.repo).resolve()
    home = Path(tempfile.mkdtemp(prefix="gm-sync-real-"))
    logs = home / "logs"
    logs.mkdir()
    hub = Hub(Path(a.gm).resolve(), home, repo, free_port(7700), logs)
    res: dict = {"gm": a.gm, "repo": str(repo), "steps": {}}
    try:
        t_index = hub.start()
        res["hub_start_and_index_s"] = round(t_index, 2)
        hub.start_node("sync")
        node_dir: list[Path] = []

        def job(label: str):
            r = hub.run_job("true", "sync", sync=True)
            v = hub.get(f"/jobs/{r['id']}")
            r["logs"] = [l["text"] for l in v["logs"] if l["stream"] == "system"]
            row = {"total_s": round(r["total"], 3), "sync_s": round(r["sync_s"], 3), "status": r["status"],
                   "log": sync_line(r)}
            m = re.search(r" in (/.+)$", row["log"])
            if m and not node_dir:
                node_dir.append(Path(m.group(1)))
            res["steps"].setdefault(label, []).append(row)
            print(f"{label:<22} total {row['total_s']:>7.3f}s  sync {row['sync_s']:>7.3f}s  {row['log']}", flush=True)
            return r

        job("first-sync")
        for _ in range(a.reps):
            job("no-change")
        victim = next(p for p in sorted(repo.rglob("*.py")) if not any(s in p.parts for s in SKIP))
        for i in range(a.reps):
            with open(victim, "a") as f:
                f.write(f"\n# sync bench edit {i} {time.time()}\n")
            job("one-file-edit")
        # Add one file and delete another, then compare trees.
        (repo / "gittem_sync_added.txt").write_text("added\n")
        gone = next(p for p in sorted(repo.rglob("*.md")) if not any(s in p.parts for s in SKIP))
        gone_rel = str(gone.relative_to(repo))
        gone_bytes = gone.read_bytes()
        gone.unlink()
        job("add-and-delete")
        hub_tree, node_tree = tree(repo), tree(node_dir[0])
        missing = sorted(set(hub_tree) - set(node_tree))
        stale = sorted(set(node_tree) - set(hub_tree))
        differ = sorted(p for p in hub_tree if p in node_tree and hub_tree[p] != node_tree[p])
        res["correctness"] = {"hub_files": len(hub_tree), "node_files": len(node_tree), "missing_on_node": missing[:20],
                              "stale_on_node": stale[:20], "content_differs": differ[:20],
                              "deleted_file_still_on_node": gone_rel in node_tree,
                              "ok": not (missing or stale or differ)}
        print(json.dumps(res["correctness"], indent=1))
        # Restore the copy so runs are repeatable.
        gone.write_bytes(gone_bytes)
        (repo / "gittem_sync_added.txt").unlink()
    finally:
        hub.stop()
        shutil.rmtree(home, ignore_errors=True)
    if a.out:
        Path(a.out).write_text(json.dumps(res, indent=1))


if __name__ == "__main__":
    main()
