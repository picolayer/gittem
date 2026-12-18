"""Wiring check: each arm answers a symbol lookup and a free-text query on a repository."""
import sys, time, json
import arms, common
repo = sys.argv[1]
names = sys.argv[2:] or list(arms.ARMS)
for n in names:
    a = arms.get(n)
    r = common.fresh_copy(repo, n)
    try:
        a.start(r)
        t = time.time(); hs = a.has_symbol(r, "LogCaptureFixture" if repo == "pytest" else "capfirst"); t1 = time.time() - t
        files, info = a.search(r, "caplog fixture does not restore the log level after the test when set_level is used")
        print(json.dumps({"arm": n, "has_symbol": hs, "lookup_s": round(t1, 2), "top": files[:6], "n": len(files)}), flush=True)
    except Exception as e:
        print(json.dumps({"arm": n, "error": repr(e)[:500]}), flush=True)
    finally:
        a.stop()
