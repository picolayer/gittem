import json, os
p = os.path.expanduser("~/ctx/results/b3.jsonl")
lines = open(p).read().splitlines()
keep, bad = [], []
for l in lines:
    d = json.loads(l)
    (bad if d["arm"] in ("gortex", "gortex+explore") and d["repo"] == "pytest" else keep).append(l)
with open(os.path.expanduser("~/ctx/results/b3_gortex_pytest_untracked.jsonl"), "a") as f:
    f.write("\n".join(bad) + "\n")
tmp = p + ".tmp"
open(tmp, "w").write("\n".join(keep) + "\n")
os.replace(tmp, p)
print("moved", len(bad), "kept", len(keep))
