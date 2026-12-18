"""Move B3 rows aside so b3.py re-runs them: python3 move_rows.py ARM ID [ID...] (moved rows go to results/b3_replaced.jsonl)."""
import json, os, sys
arm, ids = sys.argv[1], set(sys.argv[2:])
p = os.path.expanduser("~/ctx/results/b3.jsonl")
keep, bad = [], []
for l in open(p).read().splitlines():
    d = json.loads(l)
    (bad if d["arm"] == arm and d["instance_id"] in ids else keep).append(l)
with open(os.path.expanduser("~/ctx/results/b3_replaced.jsonl"), "a") as f:
    f.write("".join(x + "\n" for x in bad))
tmp = p + ".tmp"
open(tmp, "w").write("\n".join(keep) + "\n")
os.replace(tmp, p)
print("moved", len(bad), "kept", len(keep))
