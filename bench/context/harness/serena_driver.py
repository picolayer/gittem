"""Drive Serena in-process (run with Serena's own venv python).

  serena_driver.py REPO find NAME [NAME ...]   -> JSON {name: [relative_path, ...]} via find_symbol
  serena_driver.py REPO probe NAME TIMEOUT     -> seconds until find_symbol(NAME) returns a match (agent kept warm)
Reads newline-delimited commands on stdin in 'serve' mode:  serena_driver.py REPO serve
"""
import json, sys, time
from serena.agent import SerenaAgent
from serena.config.serena_config import SerenaConfig
from serena.tools import FindSymbolTool, FindReferencingSymbolsTool


def make(repo):
    cfg = SerenaConfig.from_config_file().with_headless_mode_overrides()
    agent = SerenaAgent(project=repo, serena_config=cfg)
    agent.execute_task(lambda: None)
    return agent


def find(agent, name, substring=True):
    tool = agent.get_tool(FindSymbolTool)
    out = tool.apply(name_path_pattern=name, substring_matching=substring, include_info=False, max_matches=-1)
    try:
        data = json.loads(out)
    except Exception:
        return [], out[:200]
    paths = []

    def walk(items):
        for it in items if isinstance(items, list) else [items]:
            if isinstance(it, dict):
                p = it.get("relative_path")
                if p and p not in paths:
                    paths.append(p)
                for v in it.values():
                    if isinstance(v, (list, dict)):
                        walk(v)
    walk(data)
    return paths, None


def main():
    repo, mode = sys.argv[1], sys.argv[2]
    agent = make(repo)
    try:
        if mode == "find":
            res = {}
            for n in sys.argv[3:]:
                res[n] = find(agent, n)[0]
            print(json.dumps(res))
        elif mode == "refs":  # argv[3]: JSON list of [name_path, relative_path]
            tool = agent.get_tool(FindReferencingSymbolsTool)
            res = {}
            for key, cands, rel in json.loads(sys.argv[3]):  # the first name path Serena accepts
                t = time.perf_counter()
                errs = []
                for name_path in cands:
                    try:
                        res[key] = {"out": tool.apply(name_path=name_path, relative_path=rel), "name_path": name_path, "s": time.perf_counter() - t}
                        break
                    except Exception as e:
                        errs.append(f"{name_path}: {e!r}"[:200])
                else:
                    res[key] = {"error": " | ".join(errs)[:600], "s": time.perf_counter() - t}
            print(json.dumps(res))
        elif mode == "serve":
            print(json.dumps({"ready": True}), flush=True)
            for line in sys.stdin:
                req = json.loads(line)
                t = time.perf_counter()
                paths, err = find(agent, req["name"], req.get("substring", True))
                print(json.dumps({"paths": paths, "err": err, "s": time.perf_counter() - t}), flush=True)
    finally:
        agent.on_shutdown(timeout=5)


if __name__ == "__main__":
    main()
