//! Hand other tools' worktree lifecycle to gittem.
//!
//! - **Claude Code**: `WorktreeCreate` / `WorktreeRemove` hooks in `~/.claude/settings.json`, so
//!   `claude --worktree` and subagent worktrees are gittem worktrees (Claude Code then never runs
//!   `git worktree` itself).
//! - **T3 Code**: `worktreeLayout` in the project's `t3.json`: T3 Code runs gittem to make and remove
//!   each thread's worktree.
//! - **Orca, Conductor**: they make worktrees themselves, then run the project's setup script and,
//!   before deleting one, its archive script (`orca.yaml`, `conductor.json`). gittem sets the
//!   worktree up (installed folders copied from the template) and tears it down.
//! - **Codex** (the app): `[setup]` and `[cleanup]` scripts in `.codex/environments/environment.toml`,
//!   run in each worktree it makes and before it deletes one. The worktree is `$CODEX_WORKTREE_PATH`.
//! - **Cursor**: `setup-worktree` commands in `.cursor/worktrees.json`, run in each worktree it makes.
//!   It has nothing to run before deleting one: the hub stops a deleted worktree's services.
//!
//! Anything else that makes plain worktrees: run `gm worktree setup` in them.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use crate::impact::shell_quote;

pub const TOOLS: &[&str] = &["claude", "t3", "orca", "conductor", "codex", "cursor"];

/// How hooks in a project's files call gm: by name when it's on PATH, so the file can be shared,
/// else by full path, quoted for the shell that runs it.
pub(crate) fn gm() -> String {
    if gm_on_path().is_some() { "gm".into() } else { shell_quote(&this_gm()) }
}

/// How hooks in a person's own settings call gm: always by full path. An app opened from the Dock
/// or a launcher gets a short PATH without `~/.cargo/bin` or `~/.local/bin`, and a bare `gm`
/// isn't found there. Quoted for the shell that runs it.
pub(crate) fn gm_path() -> String {
    shell_quote(&gm_on_path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(this_gm))
}

fn gm_on_path() -> Option<PathBuf> {
    std::env::split_paths(&crate::toolchain::path_env()).map(|d| d.join("gm")).find(|p| p.is_file())
}

fn this_gm() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "gm".into())
}

pub(crate) fn claude_settings() -> PathBuf {
    let home = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".claude"));
    home.join("settings.json")
}

pub(crate) fn read_json_file(p: &Path) -> Result<Value> {
    match std::fs::read_to_string(p) {
        Ok(t) if t.trim().is_empty() => Ok(json!({})),
        Ok(t) => serde_json::from_str(&t).map_err(|e| anyhow!("{} isn't valid JSON ({e}): fix it first", p.display())),
        Err(_) => Ok(json!({})),
    }
}

pub(crate) fn write_json_file(p: &Path, v: &Value) -> Result<()> {
    if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!("{} is a link: gittem won't write through it. Add the settings to the file it points to", p.display());
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    crate::files::write_keeping_mode(p, (serde_json::to_string_pretty(v)? + "\n").as_bytes())?;
    Ok(())
}

/// The hook entries gittem owns in Claude Code's settings.
fn claude_hooks() -> [(&'static str, String); 2] {
    let gm = gm_path();
    [
        ("WorktreeCreate", format!("{gm} worktree hook claude-create")),
        ("WorktreeRemove", format!("{gm} worktree hook claude-remove")),
    ]
}

fn is_ours(cmd: &str) -> bool {
    cmd.contains("worktree hook claude-")
}

pub struct Done {
    pub file: PathBuf,
    pub what: String,
}

pub fn install(tool: &str, repo_root: Option<&Path>, remove: bool) -> Result<Done> {
    match tool {
        "claude" => claude(remove),
        "t3" => t3(repo_root.ok_or_else(|| anyhow!("run it in the repository"))?, remove),
        "orca" => orca(repo_root.ok_or_else(|| anyhow!("run it in the repository"))?, remove),
        "conductor" => conductor(repo_root.ok_or_else(|| anyhow!("run it in the repository"))?, remove),
        "codex" => codex(repo_root.ok_or_else(|| anyhow!("run it in the repository"))?, remove),
        // Grok Build, formerly Cursor, still reads `.cursor/worktrees.json`.
        "cursor" | "grok" => cursor(repo_root.ok_or_else(|| anyhow!("run it in the repository"))?, remove),
        _ => bail!("unknown tool {tool}: one of {}", TOOLS.join(", ")),
    }
}

fn claude(remove: bool) -> Result<Done> {
    let file = claude_settings();
    let mut v = read_json_file(&file)?;
    let hooks = v
        .as_object_mut()
        .ok_or_else(|| anyhow!("{} isn't a JSON object", file.display()))?
        .entry("hooks")
        .or_insert_with(|| json!({}));
    for (event, cmd) in claude_hooks() {
        let list = hooks
            .as_object_mut()
            .ok_or_else(|| anyhow!("hooks isn't an object"))?
            .entry(event)
            .or_insert_with(|| json!([]));
        let arr = list.as_array_mut().ok_or_else(|| anyhow!("hooks.{event} isn't a list"))?;
        // Drop ours (any version), then add the current one.
        arr.retain(|m| {
            !m["hooks"].as_array().is_some_and(|h| h.iter().any(|h| h["command"].as_str().is_some_and(is_ours)))
        });
        if !remove {
            if arr.iter().any(|m| m["hooks"].as_array().is_some_and(|h| !h.is_empty())) {
                bail!(
                    "{} already has a {event} hook from another tool: Claude Code runs only one. Remove it first",
                    file.display()
                );
            }
            arr.push(json!({ "hooks": [{ "type": "command", "command": cmd }] }));
        }
    }
    if let Some(h) = v["hooks"].as_object_mut() {
        h.retain(|_, l| !l.as_array().is_some_and(|a| a.is_empty()));
    }
    write_json_file(&file, &v)?;
    Ok(Done {
        file,
        what: if remove {
            "removed the WorktreeCreate and WorktreeRemove hooks".into()
        } else {
            "claude --worktree and subagent worktrees are now gittem worktrees (restart running sessions)".into()
        },
    })
}

fn t3(root: &Path, remove: bool) -> Result<Done> {
    let file = root.join("t3.json");
    let mut v = read_json_file(&file)?;
    let o = v.as_object_mut().ok_or_else(|| anyhow!("t3.json isn't a JSON object"))?;
    if remove {
        o.shift_remove("worktreeLayout");
    } else {
        if let Some(c) = o.get("worktreeLayout").and_then(|w| w["create"].as_str())
            && !c.contains("gm worktree")
            && !c.contains("gm' worktree")
        {
            bail!("t3.json already has a worktreeLayout of its own: remove it first");
        }
        let gm = gm();
        o.insert(
            "worktreeLayout".into(),
            json!({
                "create": format!("{gm} worktree new \"$T3_WORKTREE_BRANCH\" --base \"$T3_WORKTREE_BASE\" --path \"$T3_WORKTREE_PROJECT_PATH\" --by t3code --quiet"),
                "remove": format!("{gm} worktree rm --force $([ -n \"$T3_WORKTREE_BRANCH\" ] && echo --delete-branch) \"$T3_WORKTREE_PROJECT_PATH\""),
            }),
        );
    }
    write_json_file(&file, &v)?;
    Ok(Done {
        file,
        what: if remove {
            "removed worktreeLayout".into()
        } else {
            "T3 Code threads now get gittem worktrees (approve the commands once in T3 Code's project settings; commit t3.json to share it)".into()
        },
    })
}

const ORCA_BLOCK: &str = "scripts:\n  setup: gm worktree setup --by orca\n  archive: gm worktree teardown\n";

fn orca(root: &Path, remove: bool) -> Result<Done> {
    let file = root.join("orca.yaml");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    if remove {
        if text.contains(ORCA_BLOCK) {
            std::fs::write(&file, text.replace(ORCA_BLOCK, ""))?;
        }
        return Ok(Done { file, what: "removed gittem's scripts".into() });
    }
    if text.contains("gm worktree setup") {
        return Ok(Done { file, what: "already set up".into() });
    }
    let has_scripts = text.lines().any(|l| l.trim_end() == "scripts:" || l.starts_with("scripts:"));
    if has_scripts {
        bail!(
            "orca.yaml already has scripts: add these to it yourself:\n\n  setup: gm worktree setup --by orca\n  archive: gm worktree teardown\n\n(put `gm worktree setup --by orca` first in an existing setup script)"
        );
    }
    let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    std::fs::write(&file, format!("{text}{sep}{ORCA_BLOCK}"))?;
    Ok(Done { file, what: "Orca runs gittem's setup in each new worktree and its teardown before deleting one (commit orca.yaml to share it; Settings → Repository → Command source must include orca.yaml)".into() })
}

fn conductor(root: &Path, remove: bool) -> Result<Done> {
    let file = root.join("conductor.json");
    let mut v = read_json_file(&file)?;
    let o = v.as_object_mut().ok_or_else(|| anyhow!("conductor.json isn't a JSON object"))?;
    let scripts = o.entry("scripts").or_insert_with(|| json!({}));
    let s = scripts.as_object_mut().ok_or_else(|| anyhow!("scripts isn't an object"))?;
    if remove {
        s.retain(|_, c| !c.as_str().is_some_and(|c| c.contains("gm worktree")));
    } else {
        for (k, cmd) in [("setup", "gm worktree setup --by conductor"), ("archive", "gm worktree teardown")] {
            match s.get(k).and_then(Value::as_str) {
                Some(c) if c.contains("gm worktree") => {}
                Some(c) => {
                    s.insert(k.into(), json!(format!("{cmd} && {c}")));
                }
                None => {
                    s.insert(k.into(), json!(cmd));
                }
            }
        }
    }
    write_json_file(&file, &v)?;
    Ok(Done {
        file,
        what: if remove {
            "removed gittem's scripts".into()
        } else {
            "Conductor runs gittem's setup in each new workspace and its teardown when archiving".into()
        },
    })
}

const CODEX_FILE: &str = ".codex/environments/environment.toml";

/// Put `line` first in a script (a line of its own, so the rest still runs if it fails), or take
/// gittem's lines out of it.
fn with_line(script: &str, line: &str, remove: bool) -> String {
    let rest: Vec<&str> =
        script.lines().filter(|l| !l.contains(" worktree setup --by ") && !l.contains(" worktree teardown ")).collect();
    let rest = rest.join("\n");
    let rest = rest.trim_matches('\n');
    match (remove, rest.is_empty()) {
        (true, _) => rest.to_string(),
        (false, true) => line.to_string(),
        (false, false) => format!("{line}\n{rest}"),
    }
}

/// The Codex app's local environment: gittem's setup runs first in `[setup]` (and in each
/// platform's own `[setup.macos]` and `[setup.linux]`, which replace it there), its teardown first
/// in `[cleanup]`. Actions and the rest are kept.
fn codex(root: &Path, remove: bool) -> Result<Done> {
    let file = root.join(CODEX_FILE);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    // Edited in place: the app's order, comments and quoting stay as they were.
    let mut doc: toml_edit::DocumentMut = if text.trim().is_empty() {
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
        let mut d = toml_edit::DocumentMut::new();
        d["version"] = toml_edit::value(1);
        d["name"] = toml_edit::value(name);
        d
    } else {
        text.parse().map_err(|e| anyhow!("{} doesn't parse ({e}): fix it first", file.display()))?
    };
    let gm = gm();
    let setup = format!("{gm} worktree setup --by codex \"${{CODEX_WORKTREE_PATH:-$PWD}}\"");
    let cleanup = format!("{gm} worktree teardown \"${{CODEX_WORKTREE_PATH:-$PWD}}\"");
    fn set(t: &mut toml_edit::Table, line: &str, remove: bool) {
        let script = t.get("script").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let new = with_line(&script, line, remove);
        // Several lines go in a literal block, as the app writes them.
        let block = format!("'''\n{new}\n'''");
        let v = if new.contains('\n') && !new.contains("'''") {
            block.parse::<toml_edit::Value>().unwrap_or_else(|_| new.clone().into())
        } else {
            new.into()
        };
        t["script"] = toml_edit::Item::Value(v);
    }
    for (section, line) in [("setup", &setup), ("cleanup", &cleanup)] {
        if doc.get(section).is_none() {
            doc[section] = toml_edit::Item::Table(toml_edit::Table::new());
        }
        let t = doc[section].as_table_mut().ok_or_else(|| anyhow!("[{section}] in {CODEX_FILE} isn't a table"))?;
        set(t, line, remove);
        if section == "setup" {
            for os in ["macos", "linux"] {
                if let Some(o) = t.get_mut(os).and_then(|v| v.as_table_mut()) {
                    set(o, line, remove);
                }
            }
        }
    }
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&file, doc.to_string())?;
    Ok(Done {
        file,
        what: if remove {
            "removed gittem's setup and cleanup lines".into()
        } else {
            "the Codex app runs gittem's setup in each new worktree and its teardown before deleting one (commit the file to share it)".into()
        },
    })
}

const CURSOR_FILE: &str = ".cursor/worktrees.json";

/// Cursor's worktree setup: gittem's setup first in `setup-worktree`, and in `setup-worktree-unix`
/// when there is one (it replaces the other on macOS and Linux).
fn cursor(root: &Path, remove: bool) -> Result<Done> {
    let file = root.join(CURSOR_FILE);
    let mut v = read_json_file(&file)?;
    let o = v.as_object_mut().ok_or_else(|| anyhow!("{CURSOR_FILE} isn't a JSON object"))?;
    let line = format!("{} worktree setup --by cursor", gm());
    for key in ["setup-worktree", "setup-worktree-unix"] {
        if key == "setup-worktree-unix" && !o.contains_key(key) {
            continue;
        }
        let list = o.entry(key).or_insert_with(|| json!([]));
        if let Some(path) = list.as_str() {
            bail!("{key} in {CURSOR_FILE} names a script ({path}): put `{line}` first in it yourself");
        }
        let arr = list.as_array_mut().ok_or_else(|| anyhow!("{key} in {CURSOR_FILE} isn't a list"))?;
        arr.retain(|c| !c.as_str().is_some_and(|c| c.contains("worktree setup --by cursor")));
        if !remove {
            arr.insert(0, json!(line));
        }
    }
    o.retain(|_, l| !l.as_array().is_some_and(|a| a.is_empty()));
    write_json_file(&file, &v)?;
    Ok(Done {
        file,
        what: if remove {
            "removed gittem's setup command".into()
        } else {
            "Grok Build (formerly Cursor) runs gittem's setup in each new worktree; when it deletes one, the hub stops that worktree's services (commit the file to share it)".into()
        },
    })
}

/// Which integrations are in place.
pub fn status(repo_root: Option<&Path>) -> Vec<(String, bool, String)> {
    let mut out = Vec::new();
    let file = claude_settings();
    let v = read_json_file(&file).unwrap_or(Value::Null);
    let on = v["hooks"]["WorktreeCreate"].as_array().is_some_and(|a| {
        a.iter().any(|m| {
            m["hooks"].as_array().is_some_and(|h| h.iter().any(|h| h["command"].as_str().is_some_and(is_ours)))
        })
    });
    out.push(("claude".into(), on, file.to_string_lossy().into_owned()));
    if let Some(r) = repo_root {
        let t3 = read_json_file(&r.join("t3.json")).unwrap_or(Value::Null);
        out.push((
            "t3".into(),
            t3["worktreeLayout"]["create"].as_str().is_some_and(|c| c.contains("worktree new")),
            r.join("t3.json").to_string_lossy().into_owned(),
        ));
        let orca = std::fs::read_to_string(r.join("orca.yaml")).unwrap_or_default();
        out.push((
            "orca".into(),
            orca.contains("gm worktree setup"),
            r.join("orca.yaml").to_string_lossy().into_owned(),
        ));
        let c = read_json_file(&r.join("conductor.json")).unwrap_or(Value::Null);
        out.push((
            "conductor".into(),
            c["scripts"]["setup"].as_str().is_some_and(|c| c.contains("gm worktree")),
            r.join("conductor.json").to_string_lossy().into_owned(),
        ));
        let codex = std::fs::read_to_string(r.join(CODEX_FILE)).unwrap_or_default();
        out.push((
            "codex".into(),
            codex.contains("worktree setup --by codex"),
            r.join(CODEX_FILE).to_string_lossy().into_owned(),
        ));
        let cur = read_json_file(&r.join(CURSOR_FILE)).unwrap_or(Value::Null);
        let on = cur["setup-worktree"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c.as_str().is_some_and(|c| c.contains("worktree setup --by cursor"))));
        out.push(("cursor".into(), on, r.join(CURSOR_FILE).to_string_lossy().into_owned()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_hooks_install_and_remove() {
        let dir = std::env::temp_dir().join(format!("gm-integrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"model":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"say done"}]}]}}"#,
        )
        .unwrap();
        // SAFETY: tests in this module run alone on this variable.
        unsafe { std::env::set_var("CLAUDE_CONFIG_DIR", &dir) };
        claude(false).unwrap();
        claude(false).unwrap();
        let v = read_json_file(&dir.join("settings.json")).unwrap();
        assert_eq!(v["model"], "x");
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert_eq!(v["hooks"]["WorktreeCreate"].as_array().unwrap().len(), 1, "installing twice adds it once");
        assert!(status(None)[0].1);
        claude(true).unwrap();
        let v = read_json_file(&dir.join("settings.json")).unwrap();
        assert!(v["hooks"].get("WorktreeCreate").is_none());
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1);
        unsafe { std::env::remove_var("CLAUDE_CONFIG_DIR") };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_files() {
        let dir = std::env::temp_dir().join(format!("gm-integrate-p-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("conductor.json"), r#"{"scripts":{"setup":"bun install"}}"#).unwrap();
        conductor(&dir, false).unwrap();
        let v = read_json_file(&dir.join("conductor.json")).unwrap();
        assert!(v["scripts"]["setup"].as_str().unwrap().starts_with("gm worktree setup --by conductor && bun install"));
        std::fs::write(dir.join("orca.yaml"), "issueCommand: x\n").unwrap();
        orca(&dir, false).unwrap();
        assert!(std::fs::read_to_string(dir.join("orca.yaml")).unwrap().ends_with(ORCA_BLOCK));
        orca(&dir, true).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("orca.yaml")).unwrap(), "issueCommand: x\n");
        t3(&dir, false).unwrap();
        let v = read_json_file(&dir.join("t3.json")).unwrap();
        assert!(v["worktreeLayout"]["create"].as_str().unwrap().contains("--path \"$T3_WORKTREE_PROJECT_PATH\""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_and_cursor_files() {
        let dir = std::env::temp_dir().join(format!("gm-integrate-c-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".codex/environments")).unwrap();
        // As the Codex app writes it: a setup script, a macOS one, and actions.
        let original = "# THIS IS AUTOGENERATED. DO NOT EDIT MANUALLY\nversion = 1\nname = \"x\"\n\n[setup]\nscript = '''\npnpm install\npnpm build\n'''\n\n[setup.macos]\nscript = \"./scripts/mac.sh\"\n\n[[actions]]\nname = \"Run\"\nicon = \"run\"\ncommand = \"pnpm dev\"\n";
        std::fs::write(dir.join(CODEX_FILE), original).unwrap();
        codex(&dir, false).unwrap();
        codex(&dir, false).unwrap();
        let text = std::fs::read_to_string(dir.join(CODEX_FILE)).unwrap();
        assert!(
            text.starts_with(
                "# THIS IS AUTOGENERATED. DO NOT EDIT MANUALLY\nversion = 1\nname = \"x\"\n\n[setup]\nscript = '''\n"
            ),
            "order and quoting are kept: {text}"
        );
        let t: toml::Table = toml::from_str(&text).unwrap();
        let setup = t["setup"]["script"].as_str().unwrap();
        assert!(
            setup.lines().next().unwrap().contains("worktree setup --by codex \"${CODEX_WORKTREE_PATH:-$PWD}\""),
            "{setup}"
        );
        assert!(setup.trim_end().ends_with("\npnpm install\npnpm build"), "{setup}");
        assert_eq!(setup.matches("worktree setup").count(), 1, "twice adds it once");
        assert!(
            t["setup"]["macos"]["script"]
                .as_str()
                .unwrap()
                .trim_end()
                .ends_with("\"${CODEX_WORKTREE_PATH:-$PWD}\"\n./scripts/mac.sh")
        );
        assert!(
            t["cleanup"]["script"].as_str().unwrap().contains("worktree teardown \"${CODEX_WORKTREE_PATH:-$PWD}\"")
        );
        assert_eq!(t["actions"].as_array().unwrap()[0]["command"].as_str(), Some("pnpm dev"));
        assert!(status(Some(&dir)).iter().any(|(n, on, _)| n == "codex" && *on));
        codex(&dir, true).unwrap();
        let t: toml::Table = toml::from_str(&std::fs::read_to_string(dir.join(CODEX_FILE)).unwrap()).unwrap();
        assert_eq!(t["setup"]["script"].as_str().map(str::trim_end), Some("pnpm install\npnpm build"));
        assert_eq!(t["setup"]["macos"]["script"].as_str().map(str::trim_end), Some("./scripts/mac.sh"));
        assert_eq!(t["cleanup"]["script"].as_str(), Some(""));

        std::fs::create_dir_all(dir.join(".cursor")).unwrap();
        std::fs::write(dir.join(CURSOR_FILE), r#"{"setup-worktree":["pnpm bootstrap"]}"#).unwrap();
        cursor(&dir, false).unwrap();
        cursor(&dir, false).unwrap();
        let v = read_json_file(&dir.join(CURSOR_FILE)).unwrap();
        let a = v["setup-worktree"].as_array().unwrap();
        assert_eq!(a.len(), 2);
        assert!(a[0].as_str().unwrap().contains("worktree setup --by cursor") && a[1] == "pnpm bootstrap");
        assert!(v.get("setup-worktree-unix").is_none(), "no unix list is made up");
        assert!(status(Some(&dir)).iter().any(|(n, on, _)| n == "cursor" && *on));
        cursor(&dir, true).unwrap();
        assert_eq!(read_json_file(&dir.join(CURSOR_FILE)).unwrap()["setup-worktree"], json!(["pnpm bootstrap"]));
        std::fs::write(dir.join(CURSOR_FILE), r#"{"setup-worktree":"./setup.sh"}"#).unwrap();
        assert!(cursor(&dir, false).is_err(), "a script path is left to the person");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
