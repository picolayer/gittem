"""B3 helpers: identifier extraction (for the plain arm and the symbol-lookup variants), path
normalisation and scoring. Sealed before any arm ran."""
import re, subprocess
from collections import Counter, OrderedDict

STOP = set("""a an and are as at be but by can could did do does for from had has have how i if in into is it its
let may me my no not of on or our should so than that the their them then there these they this to too us use
used using was we were what when where which while who why will with would you your yes none true false self cls
python django pytest test tests error errors issue bug fix example note see also new old""".split())


def identifiers(text, limit=30):
    """Identifiers an engineer would grep for, in order of first appearance: backticked spans
    (split into names), dotted names (each part and the last one), CamelCase and snake_case words."""
    found = OrderedDict()

    def add(tok):
        tok = tok.strip("._-:()[]{}'\"")
        if len(tok) < 3 or tok.lower() in STOP or tok.isdigit():
            return
        if not re.match(r"^[A-Za-z_][A-Za-z0-9_]*$", tok):
            return
        found.setdefault(tok, None)

    for span in re.findall(r"`+([^`]+)`+", text):
        for part in re.findall(r"[A-Za-z_][A-Za-z0-9_.]*", span):
            for p in part.split("."):
                add(p)
    for dotted in re.findall(r"\b[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)+\b", text):
        for p in dotted.split("."):
            if "_" in p or re.search(r"[a-z][A-Z]", p) or p[:1].isupper():
                add(p)
        add(dotted.split(".")[-1])
    for w in re.findall(r"\b[A-Z][a-z0-9]+(?:[A-Z][a-z0-9]*)+\b", text):  # CamelCase
        add(w)
    for w in re.findall(r"\b[a-z0-9]+(?:_[a-z0-9]+)+\b", text):  # snake_case
        add(w)
    for w in re.findall(r"\b_[a-z0-9_]+\b", text):
        add(w)
    return list(found)[:limit]


def plain_rank(repo_dir, text, glob_type="py"):
    """The plain arm: rg each identifier (fixed string, whole word), rank files by total hits."""
    ids = identifiers(text)
    hits = Counter()
    first = {}
    for k, ident in enumerate(ids):
        types = [glob_type] if isinstance(glob_type, str) else list(glob_type)
        p = subprocess.run(["rg", "-c", "-w", "-F", *[x for t in types for x in ("-t", t)], ident, "."], cwd=repo_dir, capture_output=True, text=True)
        for line in p.stdout.splitlines():
            path, _, n = line.rpartition(":")
            path = path[2:] if path.startswith("./") else path
            hits[path] += int(n)
            first.setdefault(path, k)
    return [p for p, _ in sorted(hits.items(), key=lambda x: (-x[1], first[x[0]], x[0]))], ids


def norm(path, root):
    path = str(path)
    root = str(root).rstrip("/") + "/"
    if path.startswith(root):
        path = path[len(root):]
    if path.startswith("./"):
        path = path[2:]
    return path.split(":")[0]


def dedup(paths):
    out = []
    for p in paths:
        if p and p not in out:
            out.append(p)
    return out


def score(ranked, gold):
    ranked = dedup(ranked)
    gold = set(gold)
    r5 = len(gold & set(ranked[:5])) / len(gold)
    r10 = len(gold & set(ranked[:10])) / len(gold)
    p5 = len(gold & set(ranked[:5])) / 5
    mrr = 0.0
    for i, p in enumerate(ranked[:50]):
        if p in gold:
            mrr = 1 / (i + 1)
            break
    return {"recall@5": r5, "recall@10": r10, "precision@5": p5, "mrr": mrr, "returned": len(ranked)}
