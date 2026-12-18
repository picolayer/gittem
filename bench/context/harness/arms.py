"""One class per arm: how it indexes, updates, searches and answers a symbol lookup.
Every command runs with the arm's throwaway HOME (common.arm_env)."""
import json, os, re, signal, subprocess, time, shutil, socket
from pathlib import Path
from urllib.parse import quote

import common
from common import CTX, arm_env, run
import b3_lib

TOOLS = CTX / "tools"


def _proc_hwm(patterns):
    """Max VmHWM (kB) over running processes whose cmdline contains any pattern."""
    best = 0
    for pid in os.listdir("/proc"):
        if not pid.isdigit():
            continue
        try:
            cmd = open(f"/proc/{pid}/cmdline", "rb").read().replace(b"\0", b" ").decode(errors="ignore")
            if not any(p in cmd for p in patterns):
                continue
            for line in open(f"/proc/{pid}/status"):
                if line.startswith("VmHWM:"):
                    best = max(best, int(line.split()[1]))
        except OSError:
            pass
    return best


def _pids(pattern):
    out = []
    for pid in os.listdir("/proc"):
        if pid.isdigit():
            try:
                cmd = open(f"/proc/{pid}/cmdline", "rb").read().replace(b"\0", b" ").decode(errors="ignore")
                if pattern in cmd:
                    out.append(int(pid))
            except OSError:
                pass
    return out


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


class Arm:
    name = "?"
    daemon_patterns = []   # processes outside the timed command whose memory counts
    fresh_mode = "command"  # or "watcher"

    def env(self, **extra):
        return arm_env(self.name, {**self.extra_env(), **extra})

    def extra_env(self):
        return {}

    def sh(self, cmd, timeout=None, cwd=None, input=None):
        return run(cmd, env=self.env(), cwd=cwd, timeout=timeout or common.TIMEOUT, input=input)

    def version(self):
        return "?"

    def start(self, repo):  # daemons, hubs
        pass

    def stop(self):
        pass

    def clean(self, repo):
        pass

    def index_cmd(self, repo):
        raise NotImplementedError

    def index_paths(self, repo):
        return []

    def update(self, repo):
        """Bring the index up to date after files changed (incremental where the tool offers it)."""
        p, dt = self.sh(self.index_cmd(repo), cwd=repo)
        return dt

    def has_symbol(self, repo, name):
        raise NotImplementedError

    def search(self, repo, text):
        raise NotImplementedError


class Plain(Arm):
    name = "plain"

    def version(self):
        return run("rg --version | head -1")[0].stdout.strip()

    def index_cmd(self, repo):
        return "true"

    def update(self, repo):
        return 0.0

    def has_symbol(self, repo, name):
        p, _ = self.sh(["rg", "-l", "-w", name, "."], cwd=repo)
        return bool(p.stdout.strip())

    def search(self, repo, text, lang=None):
        types = {"python": ["py"], "go": ["go"], "rust": ["rust"], "ts": ["ts", "js"], "js": ["ts", "js"], "cs": ["cs"]}
        ranked, ids = b3_lib.plain_rank(repo, text, lang or types.get(common.lang_of(repo), ["py"]))
        return ranked, {"ids": ids}


class Sgx(Arm):
    name = "sgx"

    def extra_env(self):
        # The default `bun install` blocks onnxruntime-node's postinstall, so sgx has no vectors leg;
        # SGX_OFFLINE stops GitHub sync. Nothing else phones home.
        return {"SGX_OFFLINE": "1", "SGX_VECTORS": "0"}

    def cli(self, repo):
        return ["/opt/bun/bin/bun", str(TOOLS / "sgx/src/cli.ts"), "--root", str(repo)]

    def version(self):
        return "sgx 0.3.0 @08800ea"

    def clean(self, repo):
        shutil.rmtree(Path(repo) / ".git/sgx", ignore_errors=True)
        shutil.rmtree(Path(repo) / ".sgx", ignore_errors=True)

    def index_cmd(self, repo):
        return self.cli(repo) + ["index", "--json"]

    def index_paths(self, repo):
        return [Path(repo) / ".git/sgx", Path(repo) / ".sgx"]

    def has_symbol(self, repo, name):
        p, _ = self.sh(self.cli(repo) + ["find", name, "--limit", "5", "--json"])
        try:
            return any(h.get("qualname", "").split(".")[-1] == name for h in json.loads(p.stdout)["hits"])
        except Exception:
            return False

    def search(self, repo, text):
        p, dt = self.sh(self.cli(repo) + ["find", text, "--limit", "20", "--json"])
        d = json.loads(p.stdout)
        return [h["path"] for h in d["hits"]], {"terms": d.get("terms"), "s": dt}


class Codegraph(Arm):
    name = "codegraph"

    def extra_env(self):
        return {"CODEGRAPH_NO_UPDATE_CHECK": "1", "CODEGRAPH_NO_DOWNLOAD": "1"}

    def cli(self):
        return ["/opt/node/bin/node", str(TOOLS / "codegraph/dist/bin/codegraph.js")]

    def version(self):
        return "codegraph 1.6.7 @6b9839f (built from source, Rust kernel)"

    def clean(self, repo):
        shutil.rmtree(Path(repo) / ".codegraph", ignore_errors=True)

    def index_cmd(self, repo):
        return self.cli() + ["init", str(repo), "--yes", "--local-only"]

    def index_paths(self, repo):
        return [Path(repo) / ".codegraph"]

    def update(self, repo):
        p, dt = self.sh(self.cli() + ["sync", str(repo), "-q"])
        return dt

    def has_symbol(self, repo, name):
        p, _ = self.sh(self.cli() + ["query", name, "-p", str(repo), "-l", "5", "-j"])
        try:
            return any(r["node"]["name"] == name for r in json.loads(p.stdout))
        except Exception:
            return False

    def search(self, repo, text):
        p, dt = self.sh(self.cli() + ["explore", text, "-p", str(repo)])
        files = re.findall(r"^\*\*`([^`]+)`\*\*", p.stdout, re.M)
        return files, {"s": dt, "chars": len(p.stdout)}


class Cbm(Arm):
    name = "cbm"
    daemon_patterns = ["--cbm-daemon-internal", "--index-worker"]

    def home(self):
        return common.arm_home(self.name)

    def extra_env(self):
        h = self.home()
        return {"CBM_CACHE_DIR": str(h / "cbm-cache"), "CBM_RUNTIME_DIR": str(h / "run")}

    def bin(self):
        return str(TOOLS / "cbm/build/c/codebase-memory-mcp")

    def version(self):
        return "codebase-memory-mcp @60263f0e (built from source)"

    def start(self, repo=None):
        (self.home() / "run").mkdir(parents=True, exist_ok=True)
        os.chmod(self.home() / "run", 0o700)
        (self.home() / "cbm-cache").mkdir(parents=True, exist_ok=True)

    def stop(self):
        for pid in _pids("--cbm-daemon-internal"):
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass
        time.sleep(1)

    def project(self, repo):
        return str(repo).strip("/").replace("/", "-")

    def clean(self, repo):
        self.stop()
        shutil.rmtree(self.home() / "cbm-cache", ignore_errors=True)
        self.start()

    def index_cmd(self, repo):
        return [self.bin(), "cli", "--quiet", "index_repository", "--repo-path", str(repo)]

    def index_paths(self, repo):
        return [self.home() / "cbm-cache"]

    def tool(self, name, args):
        (self.home() / "tmp").mkdir(parents=True, exist_ok=True)
        f = self.home() / "tmp" / f"args-{os.getpid()}-{time.perf_counter_ns()}.json"  # one file per call
        f.write_text(json.dumps(args))
        p, dt = self.sh([self.bin(), "cli", "--quiet", name, "--args-file", str(f)])
        f.unlink(missing_ok=True)
        self.last_err = p.stderr
        return p.stdout, dt

    def rows(self, out):
        files = []
        for line in out.splitlines():
            parts = line.split()
            if len(parts) >= 5 and parts[1][:1].isupper() and re.match(r"^\d+-\d+$", parts[3]):
                files.append(parts[2])
        return files

    def has_symbol(self, repo, name):
        out, _ = self.tool("search_graph", {"project": self.project(repo), "name_pattern": f"^{name}$", "limit": 5})
        return name in out

    def search(self, repo, text):
        out, dt = self.tool("search_graph", {"project": self.project(repo), "query": text, "limit": 50})
        return self.rows(out), {"s": dt}


class Graphify(Arm):
    name = "graphify"

    def extra_env(self):
        return {"GRAPHIFY_BACKEND": "none", "GRAPHIFY_NO_AUTO_REFRESH": "1", "GRAPHIFY_NO_TIPS": "1", "GRAPHIFY_NO_CTA": "1"}

    def version(self):
        return "graphifyy 0.9.130 @08d047a"

    def clean(self, repo):
        shutil.rmtree(Path(repo) / "graphify-out", ignore_errors=True)

    def index_cmd(self, repo):
        return ["graphify", "update", str(repo), "--force"]

    def index_paths(self, repo):
        return [Path(repo) / "graphify-out"]

    def update(self, repo):
        p, dt = self.sh(["graphify", "update", str(repo)], cwd=repo)
        return dt

    def has_symbol(self, repo, name):
        p, _ = self.sh(["graphify", "def", name], cwd=repo)
        return p.returncode == 0 and name in p.stdout

    def search(self, repo, text):
        p, dt = self.sh(["graphify", "query", text], cwd=repo)
        files = re.findall(r"^NODE .*?\[src=(\S+)", p.stdout, re.M)
        return files, {"s": dt, "exit": p.returncode, "chars": len(p.stdout)}


class GitNexus(Arm):
    name = "gitnexus"

    def extra_env(self):
        h = common.arm_home(self.name)
        return {"GITNEXUS_HOME": str(h / ".gitnexus"), "GITNEXUS_NO_UPDATE_NOTIFIER": "1",
                "GITNEXUS_LBUG_EXTENSION_INSTALL": "load-only", "GITNEXUS_SHARED_STORE": "off", "SCARF_ANALYTICS": "false"}

    def cli(self):
        return ["/opt/node/bin/node", str(TOOLS / "gitnexus/gitnexus/dist/cli/index.js")]

    def version(self):
        return "gitnexus 1.6.12 @96ba9a46 (built from source)"

    def clean(self, repo):
        shutil.rmtree(Path(repo) / ".gitnexus", ignore_errors=True)
        shutil.rmtree(common.arm_home(self.name) / ".gitnexus", ignore_errors=True)

    def index_cmd(self, repo):
        return self.cli() + ["analyze", str(repo), "--index-only"]

    def index_paths(self, repo):
        return [Path(repo) / ".gitnexus"]

    def _json(self, out):
        i = out.find('{"')
        return json.loads(out[i:]) if i >= 0 else {}

    # Several repositories can be registered in GITNEXUS_HOME; without -r it answers from a default one.
    def has_symbol(self, repo, name):
        p, _ = self.sh(self.cli() + ["context", name, "-r", Path(repo).name], cwd=repo)
        return f'"{name}"' in p.stdout and "not found" not in p.stdout.lower()

    def search(self, repo, text):
        p, dt = self.sh(self.cli() + ["query", text, "-l", "20", "-r", Path(repo).name], cwd=repo)
        d = self._json(p.stdout)
        files = [s["filePath"] for s in d.get("process_symbols", [])] + [s["filePath"] for s in d.get("definitions", [])]
        return files, {"s": dt}


class Repowise(Arm):
    name = "repowise"

    def extra_env(self):
        return {"REPOWISE_OFFLINE": "1", "REPOWISE_SKIP_EDITOR_SETUP": "1", "REPOWISE_TELEMETRY_DISABLED": "1"}

    def version(self):
        return "repowise 0.64.1 @280fee0 (no LLM, mock embedder)"

    def clean(self, repo):
        shutil.rmtree(Path(repo) / ".repowise", ignore_errors=True)

    def index_cmd(self, repo):
        return ["repowise", "init", str(repo), "--no-prose", "--yes", "--no-editor-setup", "--no-hook", "--no-distill-hook",
                "--no-claude-md", "--no-agents", "--no-codex", "--embedder", "mock"]

    def index_paths(self, repo):
        return [Path(repo) / ".repowise"]

    def update(self, repo):
        p, dt = self.sh(["repowise", "update", str(repo), "--index-only", "--working-tree"], cwd=repo)
        return dt

    def has_symbol(self, repo, name):
        p, _ = self.sh(["repowise", "search", name, str(repo), "--mode", "symbol", "--limit", "5", "--format", "json"], cwd=repo)
        try:
            return any(r.get("name") == name or (r.get("title") or "").endswith("::" + name) for r in json.loads(p.stdout)["results"])
        except Exception:
            return False

    def search(self, repo, text):
        p, dt = self.sh(["repowise", "search", text, str(repo), "--limit", "20", "--format", "json"], cwd=repo)
        d = json.loads(p.stdout)
        return [r["path"] for r in d["results"] if r.get("path")], {"s": dt, "mode": d.get("mode")}


class Gortex(Arm):
    name = "gortex"
    daemon_patterns = ["gortex daemon"]
    fresh_mode = "watcher"

    def extra_env(self):
        return {"GORTEX_AUTOSTART": "0", "GORTEX_TELEMETRY": "0"}

    def version(self):
        return "gortex v0.64.14 @23f86800 (go build, no llama tag)"

    def g(self, *args):
        return ["gortex", *args]

    def start(self, repo=None):
        if not _pids("gortex daemon"):
            self.sh(self.g("daemon", "start", "--detach"))
            for _ in range(150):
                p, _ = self.sh(self.g("daemon", "status"))
                if "ready" in p.stdout:
                    break
                time.sleep(0.2)
        if repo and self.tracked:
            self.sh(self.g("track", str(repo), "--wait", "--loading-wait", "300s", "--wait-timeout", "60m"))

    tracked = True

    def stop(self):
        self.sh(self.g("daemon", "stop"))
        for pid in _pids("gortex daemon"):
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass
        time.sleep(1)

    def clean(self, repo):
        self.stop()
        h = common.arm_home(self.name)
        shutil.rmtree(h / ".local/share/gortex", ignore_errors=True)
        shutil.rmtree(h / ".config/gortex", ignore_errors=True)
        self.start()

    def index_cmd(self, repo):
        return self.g("track", str(repo), "--wait", "--loading-wait", "300s", "--wait-timeout", "60m")

    def index_paths(self, repo):
        return [common.arm_home(self.name) / ".local/share/gortex"]

    def update(self, repo):
        # The daemon's watcher picks up changes; --require-fresh waits until the index is fresh.
        t = time.perf_counter()
        self.sh(self.g("--require-fresh", "call", "search", "--repo", str(repo), "--format", "json", "--arg", "operation=symbols", "--arg", "query=x"))
        return time.perf_counter() - t

    def _results(self, out):
        try:
            d = json.loads(out)
        except Exception:
            return []
        return d.get("results", [])

    def has_symbol(self, repo, name):
        p, _ = self.sh(self.g("call", "search", "--repo", str(repo), "--format", "json", "--arg", "operation=symbols", "--arg", f"query={name}"))
        return any(r.get("name") == name for r in self._results(p.stdout))

    def search(self, repo, text):
        for attempt in range(10):
            p, dt = self.sh(self.g("--require-fresh", "call", "search", "--repo", str(repo), "--format", "json", "--arg", "operation=symbols", "--arg", f"query={text}"))
            if '"results"' in p.stdout:
                break
            time.sleep(3)
        files = []
        for r in self._results(p.stdout):
            ap = r.get("absolute_file_path")
            files.append(b3_lib.norm(ap, repo) if ap else r.get("file_path", "").split("/", 1)[-1])
        return files, {"s": dt}

    def explore(self, repo, text):
        """Its task-level entry: `gortex explore` (smart_context), ranked by relevant_symbols, then
        files_to_edit and working_set."""
        p, dt = self.sh(self.g("explore", "--index", str(repo), "--format", "json", "-n", "10", text), cwd=repo)
        out = p.stdout
        try:
            j = json.loads(out[out.index("{"):])
        except Exception:
            raise RuntimeError(f"explore exit {p.returncode}: {(p.stderr or out)[-300:]}")
        files = [s.get("file_path", "") for s in j.get("relevant_symbols") or []]
        files += list(j.get("files_to_edit") or [])
        files += [w.get("file", "") for w in j.get("working_set") or []]
        files = [f.split("/", 1)[-1] for f in files if f]
        return files, {"s": dt, "mode": (j.get("retrieval_note") or {}).get("verdict")}


class Serena(Arm):
    name = "serena"

    def extra_env(self):
        return {"SERENA_HOME": str(common.arm_home(self.name) / ".serena"), "SERENA_USAGE_REPORTING": "false"}

    def py(self):
        return str(common.arm_home(self.name) / ".local/share/uv/tools/serena-agent/bin/python")

    def version(self):
        return "serena-agent 2.1.1.dev0 @15c49a3 (pyright / gopls)"

    def clean(self, repo):
        shutil.rmtree(Path(repo) / ".serena", ignore_errors=True)

    def lang(self, repo):
        langs = {"python": "python", "go": "go", "rust": "rust", "ts": "typescript", "js": "typescript", "cs": "csharp"}
        if Path(repo).name in common.repos():
            return langs.get(common.lang_of(repo), "python")
        return "go" if (Path(repo) / "go.mod").exists() else "python"

    def index_cmd(self, repo):
        return ["serena", "project", "index", str(repo), "--language", self.lang(repo), "--log-level", "WARNING"]

    def index_paths(self, repo):
        return [Path(repo) / ".serena"]

    def update(self, repo):
        p, dt = self.sh(self.index_cmd(repo))  # re-requests only files whose mtime changed
        return dt

    def find(self, repo, names):
        p, dt = self.sh([self.py(), str(CTX / "harness/serena_driver.py"), str(repo), "find", *names])
        try:
            return json.loads(p.stdout.strip().splitlines()[-1]), dt
        except Exception:
            return {}, dt

    def has_symbol(self, repo, name):
        r, _ = self.find(repo, [name])
        return bool(r.get(name))

    def search(self, repo, text):
        ids = b3_lib.identifiers(text)
        r, dt = self.find(repo, ids)
        files = []
        for i in ids:
            files += r.get(i, [])
        return files, {"ids": ids, "s": dt}


class Gittem(Arm):
    name = "gittem"
    fresh_mode = "watcher"

    def __init__(self):
        self.hub = None
        self.port = None
        self.mcp = None

    def version(self):
        p, _ = self.sh(["gm", "--version"])
        snap = CTX / "gittem-snapshot.txt"  # round 3+: the hash of the source snapshot it was built from
        if snap.exists():
            return p.stdout.strip() + " (snapshot " + snap.read_text().split()[1] + ")"
        return p.stdout.strip() + " (working tree of 455a559 + uncommitted changes)"

    def clean(self, repo):
        shutil.rmtree(common.arm_home(self.name) / ".gittem/cache/parse", ignore_errors=True)

    def index_cmd(self, repo):
        return ["gm", "index", str(repo)]

    def index_paths(self, repo):
        return [common.arm_home(self.name) / ".gittem/cache/parse"]

    def update(self, repo):
        # gittem's hub reindexes on file changes; for a checkout we restart the hub (warm parse cache).
        self.stop()
        t = time.perf_counter()
        self.start(repo)
        return time.perf_counter() - t

    def token(self):
        return (common.arm_home(self.name) / ".gittem/hub.token").read_text().strip()

    def start(self, repo):
        from mcp_client import MCP
        if self.hub:
            return
        self.port = free_port()
        log = open(common.arm_home(self.name) / "hub.log", "a")
        self.hub = subprocess.Popen(["gm", "hub", "--repo", str(repo), "--listen", f"127.0.0.1:{self.port}"],
                                    env=self.env(), stdout=log, stderr=log, cwd=str(repo))
        url = f"http://127.0.0.1:{self.port}"
        for _ in range(int(os.environ.get("CTX_HUB_WAIT", "120")) * 10):
            time.sleep(0.1)
            try:
                p = subprocess.run(["curl", "-s", "-H", f"Authorization: Bearer {self.token()}", url + "/api/projects"],
                                   capture_output=True, text=True, timeout=5)
                d = json.loads(p.stdout)
                if any(x.get("status") == "ready" for x in d.get("projects", [])):
                    break
            except Exception:
                pass
        # The agent's MCP server runs in its checkout, as in real use (find_references then asks the language server).
        self.mcp = MCP(["gm", "mcp"], env=self.env(GITTEM_HUB=url), cwd=str(repo) if repo else None)

    def stop(self):
        if self.mcp:
            self.mcp.close()
            self.mcp = None
        if self.hub:
            self.hub.terminate()
            try:
                self.hub.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.hub.kill()
            self.hub = None

    def symbols(self, query, limit=None):
        args = {"query": query}
        if limit:
            args["limit"] = limit
        txt, _ = self.mcp.tool("search_symbols", args)
        try:
            return json.loads(txt)
        except Exception:
            return []

    def has_symbol(self, repo, name):
        return any(s.get("name") == name for s in self.symbols(name, 5))

    def search(self, repo, text):
        # Round 2: `explore`, its free-text retrieval (round 1 had only search_symbols, by name).
        t = time.perf_counter()
        txt, _ = self.mcp.tool("explore", {"query": text, "limit": 50, "budget": 0})
        files = [m.group(1) for m in re.finditer(r"^\d+\. (\S+)", txt, re.M)]
        return files, {"s": time.perf_counter() - t, "n": len(files)}

    def search_ids(self, repo, text):
        ids = b3_lib.identifiers(text)
        files = []
        for i in ids:
            files += [s["path"] for s in self.symbols(i)]
        return files, {"ids": ids}


ARMS = {a.name: a for a in [Plain, Sgx, Codegraph, Cbm, Graphify, GitNexus, Repowise, Gortex, Serena, Gittem]}


def get(name):
    return ARMS[name]()
