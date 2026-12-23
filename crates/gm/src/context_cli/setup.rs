//! `gm context install`: gittem's context hooks in an agent's settings (Claude Code, Codex,
//! Gemini CLI), the user's or the repository's, added once and removed without touching others'.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::Dialect;

/// The hook entries, by agent and event: (event, matcher, timeout). Timeouts are in seconds, except
/// Gemini CLI's, which are in milliseconds.
fn hooks_for(d: Dialect) -> &'static [(&'static str, Option<&'static str>, u64)] {
    match d {
        Dialect::Claude => &[
            ("SessionStart", None, 10),
            ("UserPromptSubmit", None, 10),
            ("PreToolUse", Some("Read|Edit|MultiEdit|Write|NotebookEdit|Grep|Bash"), 5),
            ("PostToolUse", Some("Edit|MultiEdit|Write|Bash"), 5),
            // A command that exits with an error isn't a PostToolUse in Claude Code.
            ("PostToolUseFailure", Some("Bash"), 5),
            ("Stop", None, 30),
        ],
        Dialect::Codex => &[
            ("SessionStart", None, 10),
            ("UserPromptSubmit", None, 10),
            ("PreToolUse", Some("^(Bash|apply_patch)$"), 10),
            ("PostToolUse", Some("^(Bash|apply_patch)$"), 10),
            ("Stop", None, 30),
        ],
        Dialect::Gemini => &[
            ("SessionStart", None, 10_000),
            ("BeforeAgent", None, 10_000),
            (
                "BeforeTool",
                Some("^(read_file|write_file|replace|run_shell_command|grep_search|search_file_content)$"),
                10_000,
            ),
            (
                "AfterTool",
                Some("^(write_file|replace|run_shell_command|read_file|grep_search|search_file_content)$"),
                10_000,
            ),
            ("PreCompress", None, 10_000),
            ("AfterAgent", None, 30_000),
        ],
    }
}

/// Whether a hook's command is one gittem installed: gm (by name, by path, or a plugin's launcher)
/// run with `context hook` and at most `--agent`, and nothing else.
fn is_ours(cmd: &str) -> bool {
    let commands = crate::text::shell_commands(cmd);
    let [c] = commands.as_slice() else { return false };
    let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
    let ([gm @ .., "context", "hook"] | [gm @ .., "context", "hook", "--agent", _]) = words.as_slice() else {
        return false;
    };
    // Earlier versions didn't quote a path with spaces: it reads as several words.
    let (Some(first), Some(last)) = (gm.first(), gm.last()) else { return false };
    matches!(last.rsplit('/').next(), Some("gm" | "gittem")) && (gm.len() == 1 || first.starts_with('/'))
}

/// The file an agent reads its hooks from: the user's, or the repository's (`project`).
pub fn hooks_file(d: Dialect, project: Option<&Path>) -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    match (d, project) {
        (Dialect::Claude, Some(r)) => r.join(".claude/settings.json"),
        (Dialect::Claude, None) => crate::worktree::integrate::claude_settings(),
        (Dialect::Codex, Some(r)) => r.join(".codex/hooks.json"),
        (Dialect::Codex, None) => std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".codex"))
            .join("hooks.json"),
        (Dialect::Gemini, Some(r)) => r.join(".gemini/settings.json"),
        (Dialect::Gemini, None) => home().join(".gemini/settings.json"),
    }
}

/// Whether the file has a hook gittem installed.
pub fn installed(file: &Path) -> bool {
    let Ok(v) = crate::worktree::integrate::read_json_file(file) else { return false };
    let groups = v["hooks"].as_object().into_iter().flatten().filter_map(|(_, g)| g.as_array()).flatten();
    groups.filter_map(|g| g["hooks"].as_array()).flatten().any(|h| h["command"].as_str().is_some_and(is_ours))
}

pub fn install(file: &Path, d: Dialect, gm: &str, remove: bool) -> anyhow::Result<()> {
    use crate::worktree::integrate::{read_json_file, write_json_file};
    let mut v = read_json_file(file)?;
    let o = v.as_object_mut().ok_or_else(|| anyhow::anyhow!("{} isn't a JSON object", file.display()))?;
    let hooks = o.entry("hooks").or_insert_with(|| json!({}));
    let h = hooks.as_object_mut().ok_or_else(|| anyhow::anyhow!("`hooks` in {} isn't an object", file.display()))?;
    // Drop ours (and groups left empty), then add them back once.
    for (_, groups) in h.iter_mut() {
        if let Some(a) = groups.as_array_mut() {
            for g in a.iter_mut() {
                if let Some(hs) = g["hooks"].as_array_mut() {
                    hs.retain(|x| !x["command"].as_str().is_some_and(is_ours));
                }
            }
            a.retain(|g| g["hooks"].as_array().is_none_or(|hs| !hs.is_empty()));
        }
    }
    h.retain(|_, g| g.as_array().is_none_or(|a| !a.is_empty()));
    if !remove {
        let cmd = match d {
            Dialect::Claude => format!("{gm} context hook"),
            Dialect::Codex => format!("{gm} context hook --agent codex"),
            Dialect::Gemini => format!("{gm} context hook --agent gemini"),
        };
        for (event, matcher, timeout) in hooks_for(d) {
            let mut g = json!({ "hooks": [{ "type": "command", "command": cmd, "timeout": timeout }] });
            if d == Dialect::Gemini {
                g["hooks"][0]["name"] = json!("gittem context");
            }
            if let Some(m) = matcher {
                g["matcher"] = json!(m);
            }
            let groups = h.entry(event.to_string()).or_insert_with(|| json!([]));
            if let Some(a) = groups.as_array_mut() {
                a.push(g);
            }
        }
    }
    if v["hooks"].as_object().is_some_and(|h| h.is_empty())
        && let Some(o) = v.as_object_mut()
    {
        o.shift_remove("hooks");
    }
    write_json_file(file, &v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// The plugins' hooks are the ones `gm context install` writes, run through the plugin's
    /// launcher with each agent's variable for the plugin's folder.
    #[test]
    fn plugin_hooks_match_the_installed_ones() {
        for (file, d, root) in [
            (
                include_str!("../../../../plugins/gittem/hooks/hooks.json"),
                Dialect::Claude,
                "\"${CLAUDE_PLUGIN_ROOT}/scripts/gm\" context hook",
            ),
            (
                include_str!("../../../../plugins/gittem/hooks/codex.json"),
                Dialect::Codex,
                "\"${PLUGIN_ROOT}/scripts/gm\" context hook --agent codex",
            ),
            (
                include_str!("../../../../plugins/gemini/hooks/hooks.json"),
                Dialect::Gemini,
                "\"${extensionPath}/scripts/gm\" context hook --agent gemini",
            ),
        ] {
            let v: Value = serde_json::from_str(file).unwrap();
            let h = v["hooks"].as_object().unwrap();
            let table = hooks_for(d);
            assert_eq!(h.len(), table.len(), "{}", d.name());
            for (event, matcher, timeout) in table {
                let g = &h[*event][0];
                assert_eq!(g["matcher"].as_str(), *matcher, "{} {event}", d.name());
                assert_eq!(g["hooks"][0]["timeout"].as_u64(), Some(*timeout), "{} {event}", d.name());
                assert_eq!(g["hooks"][0]["command"].as_str(), Some(root), "{} {event}", d.name());
            }
        }
        assert_eq!(
            include_str!("../../../../plugins/gittem/scripts/gm"),
            include_str!("../../../../plugins/gemini/scripts/gm"),
            "one launcher for every plugin"
        );
    }

    #[test]
    fn installs_hooks_once_and_removes_only_ours() {
        let dir = std::env::temp_dir().join(format!("gm-ctx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.json");
        std::fs::write(
            &f,
            r#"{"model":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"gm inbox --pending --ack"}]}]}}"#,
        )
        .unwrap();
        install(&f, Dialect::Claude, "gm", false).unwrap();
        install(&f, Dialect::Claude, "gm", false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["model"], "x");
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2, "theirs and ours, once");
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "Read|Edit|MultiEdit|Write|NotebookEdit|Grep|Bash");
        assert_eq!(v["hooks"]["PostToolUse"][0]["matcher"], "Edit|MultiEdit|Write|Bash");
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        install(&f, Dialect::Claude, "gm", true).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert!(v["hooks"].get("PreToolUse").is_none());
        std::fs::write(&f, "{}").unwrap();
        install(&f, Dialect::Claude, "gm", false).unwrap();
        install(&f, Dialect::Claude, "gm", true).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap().trim(), "{}", "nothing left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn knows_its_own_hooks_from_others() {
        for ours in [
            "gm context hook",
            "/opt/bin/gm context hook --agent codex",
            "'/opt/my tools/gm' context hook",
            "/opt/my tools/gm context hook",
            "\"${CLAUDE_PLUGIN_ROOT}/scripts/gm\" context hook",
        ] {
            assert!(is_ours(ours), "{ours}");
        }
        for theirs in [
            "./scripts/audit.sh --context hook-log",
            "notify-send 'tool context hook fired'",
            "mytool context hook",
            "gm context hook | tee hooks.log",
            "gm inbox --pending --ack",
        ] {
            assert!(!is_ours(theirs), "{theirs}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_installed_command_runs_from_a_folder_with_a_space() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("gm ctx it's {}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (gm, f) = (dir.join("gm"), dir.join("settings.json"));
        std::fs::write(&gm, "#!/bin/sh\necho \"ran $*\"\n").unwrap();
        std::fs::set_permissions(&gm, PermissionsExt::from_mode(0o755)).unwrap();
        let quoted = crate::impact::shell_quote(gm.to_str().unwrap());
        install(&f, Dialect::Claude, &quoted, false).unwrap();
        install(&f, Dialect::Claude, &quoted, false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1, "known as its own");
        let cmd = v["hooks"]["Stop"][0]["hooks"][0]["command"].as_str().unwrap();
        let out = std::process::Command::new("sh").args(["-c", cmd]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "ran context hook\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn leaves_the_rest_of_the_settings_as_they_were() {
        let dir = std::env::temp_dir().join(format!("gm-ctx-o-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.json");
        let before = "{\n  \"permissions\": {\n    \"deny\": [],\n    \"allow\": []\n  },\n  \"model\": \"x\",\n  \"hooks\": {\n    \"PostToolUse\": [\n      {\n        \"hooks\": [\n          {\n            \"type\": \"command\",\n            \"command\": \"./audit.sh --context hook-log\"\n          }\n        ]\n      }\n    ]\n  },\n  \"env\": {}\n}\n";
        std::fs::write(&f, before).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        install(&f, Dialect::Claude, "gm", false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v.as_object().unwrap().keys().collect::<Vec<_>>(), ["permissions", "model", "hooks", "env"]);
        assert_eq!(v["hooks"]["PostToolUse"].as_array().unwrap().len(), 2);
        install(&f, Dialect::Claude, "gm", true).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), before);
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&f).unwrap().permissions()) & 0o777,
            0o600
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn installs_for_codex_and_gemini() {
        let dir = std::env::temp_dir().join(format!("gm-ctx-a-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("hooks.json");
        // Another tool's hooks stay.
        std::fs::write(
            &f,
            r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"rex session-start"}]}]}}"#,
        )
        .unwrap();
        install(&f, Dialect::Codex, "gm", false).unwrap();
        install(&f, Dialect::Codex, "gm", false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
        assert!(
            v["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .ends_with("context hook --agent codex")
        );
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "^(Bash|apply_patch)$");
        let g = dir.join("settings.json");
        std::fs::write(&g, r#"{"general":{"vimMode":true}}"#).unwrap();
        install(&g, Dialect::Gemini, "gm", false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&g).unwrap()).unwrap();
        assert_eq!(v["general"]["vimMode"], true);
        assert_eq!(v["hooks"]["AfterAgent"][0]["hooks"][0]["timeout"], 30_000, "milliseconds");
        assert!(v["hooks"]["BeforeTool"][0]["matcher"].as_str().unwrap().contains("read_file"));
        install(&g, Dialect::Gemini, "gm", true).unwrap();
        assert_eq!(std::fs::read_to_string(&g).unwrap().trim(), "{\n  \"general\": {\n    \"vimMode\": true\n  }\n}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
