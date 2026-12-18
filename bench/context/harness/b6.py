"""B6 Hook latency: call each arm's hook commands directly with Claude Code hook JSON on stdin,
N times each, on the large repository; p50/p95 wall time and output size.

  python3 b6.py REPO ARM [ARM ...]
The hook commands are the ones each tool's own installer writes into Claude Code settings
(read from its source; see README). Each call gets a fresh session_id, so per-session
"shown once" suppression does not hide the work.
"""
import json, os, statistics, subprocess, sys, time, uuid
from pathlib import Path

import arms, common
from common import emit, repos, pct, CTX

N = int(os.environ.get("B6_N", "50"))
PROMPT = ("ModelAdmin.get_inlines() hook to allow setting inlines based on the request or model instance. "
          "Currently we can override get_inline_instances to do such a thing, but that requires copying a for loop.")
FILES = {"django": "django/contrib/admin/options.py", "pytest": "src/_pytest/logging.py", "caddy": "listeners.go"}
GREP = {"django": "get_inline_instances", "pytest": "LogCaptureFixture", "caddy": "ParseNetworkAddress"}


def payload(repo_dir, event, tool=None, repo="django"):
    sid = str(uuid.uuid4())
    p = {"session_id": sid, "transcript_path": f"/tmp/ctxbench/{sid}.jsonl", "cwd": str(repo_dir),
         "permission_mode": "default", "hook_event_name": event}
    f = str(Path(repo_dir) / FILES[repo])
    g = GREP[repo]
    if event == "SessionStart":
        p["source"] = "startup"
    elif event == "UserPromptSubmit":
        p["prompt"] = PROMPT
    elif event == "SubagentStart":
        p.update(agent_id="a1", agent_type="Explore")
    elif event == "Stop":
        p.update(stop_hook_active=False, last_assistant_message="Done: added ModelAdmin.get_inlines().")
    elif event == "SessionEnd":
        p["reason"] = "exit"
    if tool:
        p["tool_name"] = tool
        p["tool_use_id"] = "toolu_" + sid[:12]
        p["tool_input"] = {
            "Read": {"file_path": f},
            "Grep": {"pattern": g, "path": str(repo_dir), "output_mode": "files_with_matches"},
            "Glob": {"pattern": "**/admin/*.py" if repo == "django" else "**/*.py"},
            "Bash": {"command": f"rg -n {g} {FILES[repo].split('/')[0]}", "description": "search"},
            "Edit": {"file_path": f, "old_string": "def get_inline_instances", "new_string": "def get_inline_instances"},
        }[tool]
        if event in ("PostToolUse", "PostToolUseFailure"):
            p["tool_response"] = {"Read": {"type": "text", "file": {"filePath": f, "numLines": 120}},
                                  "Grep": {"filenames": [FILES[repo]], "numFiles": 1},
                                  "Glob": {"filenames": [FILES[repo]], "numFiles": 1},
                                  "Bash": {"stdout": f"{FILES[repo]}:600:    def {g}(self, request, obj=None):", "stderr": "", "interrupted": False},
                                  "Edit": {"filePath": f, "success": True}}[tool]
            if event == "PostToolUseFailure":
                p["error"] = "File does not exist."
                p["tool_input"] = {"file_path": str(Path(repo_dir) / "django/contrib/admin/option.py")}
    return p


def hooks_for(arm, a, r):
    """(label, argv, event, tool) for every hook the tool installs."""
    T = arms.TOOLS
    if arm == "sgx":
        c = a.cli(r) + ["hook"]
        return [("SessionStart", c, "SessionStart", None), ("UserPromptSubmit", c, "UserPromptSubmit", None),
                ("PreToolUse:Read", c, "PreToolUse", "Read"), ("PreToolUse:Edit", c, "PreToolUse", "Edit"),
                ("PreToolUse:Grep", c, "PreToolUse", "Grep"), ("PreToolUse:Bash", c, "PreToolUse", "Bash")]
    if arm == "codegraph":
        return [("UserPromptSubmit", a.cli() + ["prompt-hook"], "UserPromptSubmit", None)]
    if arm == "cbm":
        c = [a.bin(), "hook-augment"]
        return [("SessionStart", c, "SessionStart", None), ("SubagentStart", c, "SubagentStart", None),
                ("PreToolUse:Grep", c, "PreToolUse", "Grep"), ("PreToolUse:Glob", c, "PreToolUse", "Glob"),
                ("PreToolUse:Bash", c, "PreToolUse", "Bash"), ("PostToolUse:Read", c, "PostToolUse", "Read")]
    if arm == "graphify":
        return [("PreToolUse:Grep", ["graphify", "hook-guard", "search"], "PreToolUse", "Grep"),
                ("PreToolUse:Bash", ["graphify", "hook-guard", "search"], "PreToolUse", "Bash"),
                ("PreToolUse:Read", ["graphify", "hook-guard", "read"], "PreToolUse", "Read"),
                ("SessionStart:compact", ["graphify", "hook-guard", "compact"], "SessionStart", None)]
    if arm == "gitnexus":
        c = ["/opt/node/bin/node", str(T / "gitnexus/gitnexus/hooks/claude/gitnexus-hook.cjs")]
        return [("PreToolUse:Grep", c, "PreToolUse", "Grep"), ("PreToolUse:Glob", c, "PreToolUse", "Glob"),
                ("PreToolUse:Bash", c, "PreToolUse", "Bash"), ("PostToolUse:Bash", c, "PostToolUse", "Bash")]
    if arm == "repowise":
        aug = ["repowise-augment"]
        return [("SessionStart", aug, "SessionStart", None), ("SubagentStart", aug, "SubagentStart", None),
                ("PostToolUse:Grep", aug, "PostToolUse", "Grep"), ("PostToolUse:Glob", aug, "PostToolUse", "Glob"),
                ("PostToolUse:Read", aug, "PostToolUse", "Read"), ("PostToolUse:Edit", aug, "PostToolUse", "Edit"),
                ("PostToolUseFailure:Read", aug, "PostToolUseFailure", "Read"),
                ("Stop", aug + ["--decision-stop"], "Stop", None),
                ("PreToolUse:Bash(rewrite)", ["repowise-rewrite"], "PreToolUse", "Bash")]
    if arm == "gortex":
        c = ["gortex", "hook"]
        return [("SessionStart", c, "SessionStart", None), ("UserPromptSubmit", c, "UserPromptSubmit", None),
                ("PreToolUse:Read", c, "PreToolUse", "Read"), ("PreToolUse:Grep", c, "PreToolUse", "Grep"),
                ("PreToolUse:Bash", c, "PreToolUse", "Bash"), ("SubagentStart", c, "SubagentStart", None),
                ("Stop", c, "Stop", None)]
    if arm == "serena":
        h = "serena-hooks"
        return [("PreToolUse:Grep(remind)", [h, "remind", "--client=claude-code"], "PreToolUse", "Grep"),
                ("PreToolUse:Read(remind)", [h, "remind", "--client=claude-code"], "PreToolUse", "Read"),
                ("SessionStart(activate)", [h, "activate", "--client=claude-code"], "SessionStart", None),
                ("SessionEnd(cleanup)", [h, "cleanup", "--client=claude-code"], "SessionEnd", None)]
    if arm == "gittem":
        return [("Stop(inbox)", ["gm", "inbox", "--pending"], "Stop", None)]
    return []


def main():
    repo = sys.argv[1]
    for arm in sys.argv[2:]:
        a = arms.get(arm)
        r = common.fresh_copy(repo, arm)
        env = a.env()
        try:
            a.start(r)
            if arm == "gittem":
                env = a.env(GITTEM_HUB=f"http://127.0.0.1:{a.port}")
            if arm == "cbm":  # its hook only talks to a running daemon
                subprocess.run([a.bin(), "daemon", "start"], env=env, capture_output=True, timeout=60)
            for label, argv, event, tool in hooks_for(arm, a, r):
                times, sizes, codes, nonempty = [], [], [], 0
                sample = ""
                for i in range(N):
                    pl = json.dumps(payload(r, event, tool, repo))
                    t = time.perf_counter()
                    p = subprocess.run(argv, input=pl, capture_output=True, text=True, env=env, cwd=str(r), timeout=120)
                    times.append((time.perf_counter() - t) * 1000)
                    out = p.stdout + (p.stderr if arm == "gittem" else "")
                    sizes.append(len(out.encode()))
                    codes.append(p.returncode)
                    if out.strip():
                        nonempty += 1
                        sample = sample or out[:300]
                emit("b6.jsonl", bench="B6", arm=arm, arm_version=a.version(), repo=repo, commit=repos()[repo]["commit"],
                     metric="hook_latency", hook=label, n=N, p50_ms=round(pct(times, 0.5), 1), p95_ms=round(pct(times, 0.95), 1),
                     mean_out_bytes=round(statistics.mean(sizes)), max_out_bytes=max(sizes), nonempty=nonempty,
                     exit_codes=sorted(set(codes)), sample=sample)
        except Exception as e:
            emit("b6.jsonl", bench="B6", arm=arm, repo=repo, metric="error", value=repr(e)[:800])
        finally:
            if arm == "cbm":
                subprocess.run([a.bin(), "daemon", "stop"], env=env, capture_output=True, timeout=60)
            a.stop()


if __name__ == "__main__":
    main()
