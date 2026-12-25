//! The command line and the MCP server offer the same things. Every MCP tool runs from the
//! command line as `gm tool NAME`, through the server's own code. What the command line has and
//! the server's own tools don't, the server runs as that gm command: the `ci` tool's `flaky`
//! action is `gm ci flaky`. `CLI` names, for every command, the MCP tool that does the same, or
//! why there is none; a test holds both sides to it.
use serde_json::{Value, json};

/// How an agent on MCP gets what a command does.
pub enum Agent {
    /// The MCP tool that does the same.
    Tool(&'static str),
    /// Why no MCP tool does it.
    Only(&'static str),
}

const VALUES: &str = "secret values never go to agents";
const TRUST: &str = "whom to trust is a person's decision";
const INBOX: &str = "a person clears their own inbox; an agent reads what concerns its branch";
const SETTINGS: &str = "it changes a person's settings for other tools";

/// Every command, and the MCP tool that does the same.
pub const CLI: &[(&str, Agent)] = {
    use Agent::*;
    &[
        ("init", Tool("init")),
        ("onboard", Tool("onboard")),
        ("hub install", Only("it runs the hub at every login: a person's choice")),
        ("hub uninstall", Only("it undoes `gm hub install`")),
        ("hub stop", Only("it stops the server an agent talks to")),
        ("hub key add", Only(TRUST)),
        ("hub key list", Only(TRUST)),
        ("hub key revoke", Only(TRUST)),
        ("hub status", Only("an agent's tools answer, or say that no hub does")),
        ("node", Only("it starts a node, which the MCP server's run_job runs commands on")),
        ("mcp", Only("it is the MCP server")),
        ("tool", Only("it runs the MCP server's tools from the command line")),
        ("wait", Tool("wait_for")),
        ("ci report", Tool("ci")),
        ("ci times", Tool("ci")),
        ("ci verified", Tool("ci")),
        ("ci flaky", Tool("ci")),
        ("ci quarantined", Tool("ci")),
        ("ci quarantine", Tool("ci")),
        ("ci check", Tool("ci")),
        ("ci escapes", Tool("ci")),
        ("verify", Tool("verify")),
        ("verified", Tool("verified")),
        ("base", Tool("base")),
        ("generate", Tool("generate")),
        ("check", Tool("check_changes")),
        ("tools", Tool("project_tools")),
        ("config", Tool("config")),
        ("config migrate", Tool("config")),
        ("diag", Tool("diagnostics")),
        ("down", Only("it undoes a person's setup; an agent asks before it runs it")),
        ("up", Only("it starts gittem for a person: the hub, a node and the repository's setup")),
        ("secrets import", Only("it writes a first policy, once per repository, from files on this machine")),
        ("secrets sync", Only("it fetches secret values with a person's cloud credentials")),
        ("secrets list", Tool("secrets")),
        ("secrets get", Only(VALUES)),
        ("secrets set", Only(VALUES)),
        ("secrets unset", Only(VALUES)),
        ("secrets trust", Only(TRUST)),
        ("secrets approve", Only("a person answers what an agent asked for with `gm run --ask`")),
        ("secrets log", Tool("secrets")),
        ("secrets export", Only(VALUES)),
        ("ext new", Tool("extensions")),
        ("ext validate", Tool("extensions")),
        ("ext list", Tool("extensions")),
        ("ext trust", Only(TRUST)),
        ("ext untrust", Only(TRUST)),
        ("ext run", Tool("extensions")),
        ("ext log", Tool("extensions")),
        ("changelog diff", Tool("changelog")),
        ("changelog check", Tool("changelog")),
        ("changelog add", Tool("changelog")),
        ("changelog pending", Tool("changelog")),
        ("changelog release", Tool("changelog")),
        ("docs check", Tool("architecture_docs")),
        ("docs for", Tool("architecture_docs")),
        ("notes add", Tool("notes")),
        ("notes list", Tool("notes")),
        ("notes check", Tool("notes")),
        ("notes verify", Tool("notes")),
        ("notes to-check", Tool("notes")),
        ("notes import", Tool("notes")),
        ("worktree new", Tool("worktrees")),
        ("worktree list", Tool("worktrees")),
        ("worktree rm", Tool("worktrees")),
        ("worktree restore", Tool("worktrees")),
        ("worktree snapshots", Tool("worktrees")),
        ("worktree back", Tool("worktrees")),
        ("worktree setup", Tool("worktrees")),
        ("worktree teardown", Tool("worktrees")),
        ("worktree clean", Tool("worktrees")),
        ("worktree template", Tool("worktrees")),
        ("worktree mount", Only("it mounts worktrees again after the machine restarts: a person's machine setup")),
        ("worktree integrate", Only(SETTINGS)),
        ("services list", Tool("local_services")),
        ("services start", Tool("local_services")),
        ("services stop", Tool("local_services")),
        ("services restart", Tool("local_services")),
        ("services logs", Tool("local_services")),
        ("run", Tool("run_job")),
        ("coverage", Tool("coverage")),
        ("test", Tool("run_job")),
        ("deploy", Tool("detect_changes")),
        ("failures", Tool("failures")),
        ("deps", Tool("dependencies")),
        ("sbom", Tool("sbom")),
        ("design", Tool("design_system")),
        ("team status", Tool("team")),
        ("team invite", Only(TRUST)),
        ("team join", Only(TRUST)),
        ("team trust", Only(TRUST)),
        ("team remove", Only(TRUST)),
        ("inbox list", Tool("inbox")),
        ("inbox done", Only(INBOX)),
        ("inbox snooze", Only(INBOX)),
        ("inbox reopen", Only(INBOX)),
        ("effects", Tool("effects")),
        ("similar", Tool("similar")),
        ("github usage", Tool("github")),
        ("github connect", Only(TRUST)),
        ("github disconnect", Only(TRUST)),
        ("resources list", Tool("resources")),
        ("resources need", Tool("resources")),
        ("resources start", Tool("resources")),
        ("resources stop", Tool("resources")),
        ("resources memory", Tool("resources")),
        ("feedback bug", Tool("feedback")),
        ("feedback request", Tool("feedback")),
        ("feedback irrelevant", Tool("feedback")),
        ("feedback wrong", Tool("feedback")),
        ("feedback helpful", Tool("feedback")),
        ("feedback list", Tool("feedback")),
        ("feedback done", Tool("feedback")),
        ("feedback reopen", Tool("feedback")),
        ("feedback issue", Only("only a person sends a report out of this machine")),
        ("send", Tool("send_message")),
        ("cache run", Tool("cache")),
        ("cache stats", Tool("cache")),
        ("cache builds", Tool("cache")),
        ("cache on", Only(SETTINGS)),
        ("cache off", Only(SETTINGS)),
        ("cache env", Only("a shell reads it; agents gittem starts have the variables already")),
        ("context check", Tool("agent_rules")),
        ("context hook", Only("it is what agents' hooks run; the context tool gives the same answers")),
        ("context install", Only(SETTINGS)),
        ("context show", Tool("context")),
        ("context ledger", Tool("context")),
        ("explore", Tool("explore")),
        ("index", Tool("code_summary")),
    ]
};

/// MCP tools and actions that run the gm command of the same name: (tool, action, its words).
/// An empty action is a tool without actions.
pub const BY_CLI: &[(&str, &str, &[&str])] = &[
    ("ci", "report", &["ci", "report"]),
    ("ci", "times", &["ci", "times"]),
    ("ci", "verified", &["ci", "verified"]),
    ("ci", "flaky", &["ci", "flaky"]),
    ("ci", "quarantined", &["ci", "quarantined"]),
    ("ci", "quarantine", &["ci", "quarantine"]),
    ("ci", "check", &["ci", "check"]),
    ("ci", "escapes", &["ci", "escapes"]),
    ("verified", "", &["verified"]),
    ("failures", "", &["failures"]),
    ("base", "", &["base"]),
    ("generate", "", &["generate"]),
    ("sbom", "", &["sbom"]),
    ("cache", "stats", &["cache", "stats"]),
    ("cache", "run", &["cache", "run"]),
    ("cache", "builds", &["cache", "builds"]),
    ("project_tools", "", &["tools"]),
    ("config", "show", &["config"]),
    ("config", "migrate", &["config", "migrate"]),
    ("init", "", &["init"]),
    ("onboard", "", &["onboard"]),
    ("secrets", "log", &["secrets", "log"]),
    ("extensions", "list", &["ext", "list"]),
    ("extensions", "run", &["ext", "run"]),
    ("extensions", "new", &["ext", "new"]),
    ("extensions", "validate", &["ext", "validate"]),
    ("extensions", "log", &["ext", "log"]),
    ("changelog", "release", &["changelog", "release"]),
    ("notes", "check", &["notes", "check"]),
    ("notes", "verify", &["notes", "verify"]),
    ("notes", "to_check", &["notes", "to-check"]),
    ("notes", "import", &["notes", "import"]),
    ("worktrees", "teardown", &["worktree", "teardown"]),
    ("worktrees", "clean", &["worktree", "clean"]),
    ("worktrees", "template", &["worktree", "template"]),
    ("context", "ledger", &["context", "ledger"]),
];

/// Tools made only of gm commands: name and what they're for.
const NEW: &[(&str, &str)] = &[
    (
        "ci",
        "CI from GitHub Actions over time, as `gm ci`. action: report (runs, failures, and the base moving under a branch), times (how long jobs take), verified (whether CI may accept a result kept by `gm verify --record`), flaky (tests that failed and passed on the same code), quarantined (whether a run's failures are only quarantined tests), quarantine (proposed gittem.toml entries), escapes (failures that local checks missed), check (gaps in the workflow files, before they let something through: files no job checks, dead path filters, untrusted text run as code, jobs that never run, gates that pass on a failure).",
    ),
    (
        "base",
        "How far your branch is behind its base (the branch it started from; the hub keeps it fetched), the files changed on both sides, and whether to rebase now, with the command. flags: [\"--refresh\"] fetches first; a ref measures against it instead.",
    ),
    (
        "generate",
        "Bring generated files up to date with your change: run it after you change a schema, a .proto, an API definition or anything else a generator reads, instead of editing what it writes. It runs only the generators whose inputs changed, in order, and says which files they wrote. flags: [\"--list\"] shows the generators, their inputs, outputs and state; [\"--check\"] changes nothing and names what is out of date; a generator's name runs that one.",
    ),
    ("verified", "The signed result `gm verify --record` kept for a commit, and whether its signature checks out."),
    (
        "failures",
        "Whether your failing tests are your change's, before you debug them: each is labelled this change's, fails on the base too (with the CI run), flaky, or this machine (a service, program or port it needs), from test runs here, the base branch's CI and the flaky lists. flags: test ids (default: the failures of your newest test run on this code); [\"--baseline\"] first runs the unlabelled ones on the base commit, outside your checkout.",
    ),
    ("sbom", "A software bill of materials for the repository's dependencies."),
    (
        "cache",
        "The shared build cache. action: stats (what it holds and saved), run (run a command unless its outputs for exactly these inputs are already cached), builds (the compile and package caches of this repository's tools: which are on and shared between worktrees, and how to turn on the others).",
    ),
    (
        "extensions",
        "The team's own tools plugged into gittem (.gittem/extensions/). action: list (each extension, whether a person trusts it, its tools), run (call a tool: flags [\"<id>\", \"<tool>\", \"--flag\", \"value\"]; without a tool, its tools and flags), new (start one: flags [\"<id>\", \"--lang\", \"python\" or \"typescript\", \"--description\", \"what for\"]; its AGENTS.md says how to go on), validate (check a manifest; runs nothing), log (who called what). A person trusts an extension before it runs.",
    ),
    (
        "project_tools",
        "The project's tools per language: type checker, linter, formatter, tests and coverage, from gittem.toml or what the repository uses.",
    ),
    (
        "config",
        "gittem's settings files. action: show (the repository's gittem.toml and the person's: their sections, keys nothing reads, files of an older gittem), migrate (move .gittem/*.yaml into gittem.toml, comments included; flags: [\"--dry-run\"] prints it).",
    ),
    (
        "init",
        "Start a new project in a folder: git, .gittem/ settings and checks, AGENTS.md, and add it to the hub. A folder with code is onboarded instead.",
    ),
    (
        "onboard",
        "Bring an existing repository into gittem: report what it has (languages, tests, CI, agent rules, services), write gittem.toml and add it to the hub. Existing files are never changed.",
    ),
];

/// What an existing tool does when no action is given, where it had no actions before.
const DEFAULT_ACTION: &[(&str, &str)] = &[("secrets", "list"), ("context", "show"), ("config", "show")];

fn flags_schema() -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "description": "The gm command's own flags and arguments, as on the command line, e.g. [\"--days\", \"14\"]. `gm <command> --help` lists them." })
}

/// The server's tools, with the actions and tools that run gm commands added.
pub fn extend(mut tools: Value) -> Value {
    let Some(list) = tools.as_array_mut() else { return tools };
    for (name, desc) in NEW {
        let actions: Vec<&str> =
            BY_CLI.iter().filter(|(t, a, _)| t == name && !a.is_empty()).map(|(_, a, _)| *a).collect();
        let mut props = json!({ "flags": flags_schema() });
        if !actions.is_empty() {
            props["action"] = json!({ "type": "string", "enum": actions });
        }
        list.push(
            json!({ "name": name, "description": desc, "inputSchema": { "type": "object", "properties": props } }),
        );
    }
    for t in list.iter_mut() {
        let name = t["name"].as_str().unwrap_or("").to_string();
        if NEW.iter().any(|(n, _)| *n == name) {
            continue;
        }
        let added: Vec<(&str, &[&str])> =
            BY_CLI.iter().filter(|(tool, a, _)| *tool == name && !a.is_empty()).map(|(_, a, w)| (*a, *w)).collect();
        if added.is_empty() {
            continue;
        }
        let props = &mut t["inputSchema"]["properties"];
        if props.get("action").and_then(|a| a.get("enum")).is_none() {
            let default = DEFAULT_ACTION.iter().find(|(n, _)| *n == name).map(|(_, a)| *a).unwrap_or("default");
            props["action"] = json!({ "type": "string", "enum": [default] });
        }
        if let Some(e) = props["action"]["enum"].as_array_mut() {
            e.extend(added.iter().map(|(a, _)| json!(a)));
        }
        props["flags"] = flags_schema();
        let also: Vec<String> = added.iter().map(|(a, w)| format!("{a} runs `gm {}`", w.join(" "))).collect();
        let d = t["description"].as_str().unwrap_or("").to_string();
        t["description"] = json!(format!("{d} Also: {} (pass its flags in `flags`).", also.join("; ")));
    }
    tools
}

/// The gm command an MCP call runs, when it's one of those.
pub fn by_cli(tool: &str, args: &Value) -> Option<Vec<String>> {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("");
    let words = BY_CLI.iter().find(|(t, a, _)| *t == tool && *a == action).or_else(|| {
        // A tool made of commands, called without an action: its first.
        NEW.iter()
            .any(|(n, _)| *n == tool)
            .then(|| BY_CLI.iter().find(|(t, _, _)| *t == tool))
            .flatten()
            .filter(|_| action.is_empty())
    })?;
    let mut argv: Vec<String> = words.2.iter().map(|w| w.to_string()).collect();
    if let Some(f) = args.get("flags").and_then(Value::as_array) {
        argv.extend(f.iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())));
    }
    Some(argv)
}

/// Who a command the MCP server starts runs for: whatever the client, never a person.
pub fn agent_name() -> String {
    static NAME: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| crate::secrets::detect_agent().unwrap_or_else(|| "mcp".into()));
    NAME.clone()
}

/// Run a gm command for the MCP server, in its folder (the agent's checkout), against its hub. The
/// answer is the command's JSON when it has `--json`, else its text.
pub async fn run(hub: &str, token: &str, argv: Vec<String>) -> anyhow::Result<Value> {
    let exe = std::env::current_exe()?;
    let go = |json: bool| {
        let mut c = tokio::process::Command::new(&exe);
        c.args(&argv)
            .env("GITTEM_HUB", hub)
            .env("GITTEM_TOKEN", token)
            .env("GITTEM_AGENT", agent_name())
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        if json {
            c.arg("--json");
        }
        tokio::time::timeout(std::time::Duration::from_secs(600), c.output())
    };
    let mut out = go(true).await.map_err(|_| anyhow::anyhow!("`gm {}` took over 10 minutes", argv.join(" ")))??;
    if !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("unexpected argument '--json'") {
        out = go(false).await.map_err(|_| anyhow::anyhow!("`gm {}` took over 10 minutes", argv.join(" ")))??;
    }
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let tail: String =
        stderr.lines().rev().take(20).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
    if !out.status.success() && stdout.is_empty() {
        anyhow::bail!("`gm {}` failed: {tail}", argv.join(" "));
    }
    let body = serde_json::from_str(&stdout)
        .unwrap_or_else(|_| Value::String(if tail.is_empty() { stdout.clone() } else { format!("{stdout}\n{tail}") }));
    Ok(if out.status.success() { body } else { json!({ "exit": out.status.code(), "output": body }) })
}

/// `gm tool` with no name: each MCP tool and the commands that do the same, then the commands
/// no MCP tool does, and why.
pub fn listing(tools: &[String]) -> String {
    let mut out = String::new();
    let width = tools.iter().map(String::len).max().unwrap_or(0);
    for t in tools {
        let same: Vec<String> =
            CLI.iter().filter(|(_, a)| matches!(a, Agent::Tool(x) if x == t)).map(|(c, _)| format!("gm {c}")).collect();
        let same = if same.is_empty() { format!("  gm tool {t}") } else { format!("  {}", same.join(", ")) };
        out.push_str(&format!("{t:width$}{same}\n"));
    }
    out.push_str("\nOn the command line only:\n");
    for (c, a) in CLI {
        if let Agent::Only(why) = a {
            out.push_str(&format!("  gm {c}: {why}\n"));
        }
    }
    out
}

/// `gm tool` arguments: one JSON object, or KEY=VALUE pairs whose values are taken as JSON when
/// they read as JSON (numbers, true, false, lists) and as text otherwise.
pub fn parse_args(args: &[String]) -> anyhow::Result<Value> {
    if let [one] = args
        && one.trim_start().starts_with('{')
    {
        return Ok(serde_json::from_str(one)?);
    }
    let mut m = serde_json::Map::new();
    for a in args {
        let (k, v) = a
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("`{a}`: give arguments as key=value, or one JSON object"))?;
        let v = serde_json::from_str::<Value>(v)
            .ok()
            .filter(|j| !j.is_string())
            .unwrap_or_else(|| Value::String(v.to_string()));
        m.insert(k.trim_start_matches('-').to_string(), v);
    }
    Ok(Value::Object(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(c: &clap::Command, prefix: &str, out: &mut Vec<String>) {
        // One with subcommands counts itself when the list names it: it does something alone.
        // Hidden commands are gm's own plumbing (run by `gm worktree rm`, by hooks), not offered.
        let subs: Vec<&clap::Command> =
            c.get_subcommands().filter(|s| s.get_name() != "help" && !s.is_hide_set()).collect();
        if (subs.is_empty() && !prefix.is_empty()) || CLI.iter().any(|(n, _)| *n == prefix) {
            out.push(prefix.to_string());
        }
        for s in subs {
            let p = if prefix.is_empty() { s.get_name().to_string() } else { format!("{prefix} {}", s.get_name()) };
            commands(s, &p, out);
        }
    }

    /// Every command names the MCP tool that does the same, or why none does; every MCP tool runs
    /// from the command line (`gm tool`); every command the server runs exists.
    #[test]
    fn the_command_line_and_the_mcp_server_offer_the_same() {
        crate::cli::help::tests::on_a_main_stack(both_offer_the_same);
    }

    fn both_offer_the_same() {
        use clap::CommandFactory;
        let mut cli = Vec::new();
        commands(&crate::Cli::command(), "", &mut cli);
        let tools: Vec<String> = crate::mcp::tool_names();
        for c in &cli {
            let entry = CLI.iter().find(|(n, _)| n == c);
            let Some((_, agent)) = entry else {
                panic!("`gm {c}` isn't in mcp_cli::CLI: name the MCP tool that does the same, or say why there is none")
            };
            if let Agent::Tool(t) = agent {
                assert!(tools.iter().any(|x| x == t), "`gm {c}` names MCP tool `{t}`, which doesn't exist");
            }
        }
        for (c, _) in CLI {
            assert!(cli.iter().any(|x| x == c), "mcp_cli::CLI names `gm {c}`, which doesn't exist");
        }
        for (tool, action, words) in BY_CLI {
            assert!(
                cli.iter().any(|x| *x == words.join(" ")),
                "{tool} {action} runs `gm {}`, which doesn't exist",
                words.join(" ")
            );
        }
        // Each MCP tool a command names really offers what the command does.
        for (tool, action, _) in BY_CLI.iter().filter(|(_, a, _)| !a.is_empty()) {
            assert!(by_cli(tool, &json!({ "action": action })).is_some(), "{tool} {action}");
        }
    }

    #[test]
    fn reads_tool_arguments() {
        let v = parse_args(&[
            "symbol=Batcher.flush".into(),
            "depth=2".into(),
            "all=true".into(),
            "flags=[\"--days\",\"14\"]".into(),
        ])
        .unwrap();
        assert_eq!(v, json!({ "symbol": "Batcher.flush", "depth": 2, "all": true, "flags": ["--days", "14"] }));
        assert_eq!(parse_args(&[r#"{"a": 1}"#.into()]).unwrap(), json!({ "a": 1 }));
        assert_eq!(
            by_cli("ci", &json!({ "action": "flaky", "flags": ["--days", "14"] })),
            Some(vec!["ci".into(), "flaky".into(), "--days".into(), "14".into()])
        );
        assert_eq!(by_cli("ci", &json!({})), Some(vec!["ci".into(), "report".into()]));
        assert_eq!(by_cli("notes", &json!({ "action": "list" })), None, "the server's own action");
        assert_eq!(by_cli("secrets", &json!({})), None);
    }
}
