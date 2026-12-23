//! What `gm up` adds to the settings of the agents on this machine, and `gm down` takes out:
//! Claude Code doesn't read or change the secrets store with its file tools, and Codex doesn't
//! pass keys and tokens from the shell it was started in to commands.
//!
//! These are the user's own files. gm adds to them as text, so everything else in them stays as it
//! is, shows the change first, and remembers what it added so that it takes out only that.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

mod jsonc;
#[cfg(test)]
mod tests;

const DENY: [&str; 2] = ["permissions", "deny"];
const POLICY: &str = "shell_environment_policy";
/// Codex keeps variables named like keys and tokens unless this is false.
const EXCLUDES: &str = "ignore_default_excludes";

/// What gm added to a file: enough to take out that and nothing else.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Added {
    /// Claude Code's rules; empty for Codex.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rules: Vec<String>,
    /// How many of the keys around it were there before.
    had: usize,
    /// gm made the file.
    #[serde(default)]
    new: bool,
}

/// A change to one settings file.
struct Change {
    file: PathBuf,
    before: String,
    after: String,
    added: Added,
}

/// The agents' settings folders, and gm's own.
struct Places {
    claude: PathBuf,
    codex: PathBuf,
    gittem: PathBuf,
    home: PathBuf,
}

impl Places {
    fn of_this_machine() -> Places {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        Places {
            claude: set("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude")),
            codex: set("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            gittem: crate::sysdetect::gittem_dir(),
            home,
        }
    }

    fn record(&self) -> PathBuf {
        self.gittem.join("secrets").join("agent-settings.json")
    }

    fn recorded(&self) -> BTreeMap<PathBuf, Added> {
        std::fs::read(self.record()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn remember(&self, all: &BTreeMap<PathBuf, Added>) -> Result<()> {
        if all.is_empty() {
            return match std::fs::remove_file(self.record()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        Ok(crate::files::write_private(&self.record(), &serde_json::to_vec_pretty(all)?)?)
    }

    /// The rules that keep Claude Code's file tools out of the store. `Read` also covers the file
    /// commands it recognizes in Bash (`cat`, `head`), and `Edit` its other tools that write.
    fn rules(&self) -> Vec<String> {
        let store = self.gittem.join("secrets");
        // `/x` in a rule is relative to the settings file: an absolute path has two slashes.
        let at = match store.strip_prefix(&self.home) {
            Ok(rest) if !self.home.as_os_str().is_empty() => format!("~/{}", rest.display()),
            _ => format!("/{}", store.display()),
        };
        vec![format!("Read({at}/**)"), format!("Edit({at}/**)")]
    }
}

/// The text of a settings file; empty when there is none.
fn read(file: &Path) -> Result<String> {
    match std::fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        r => r.with_context(|| format!("can't read {}", file.display())),
    }
}

fn claude(file: PathBuf, rules: Vec<String>) -> Result<Option<Change>> {
    let before = read(&file)?;
    let v = jsonc::parse(&before)?;
    let there = |r: &String| v["permissions"]["deny"].as_array().is_some_and(|d| d.iter().any(|x| x == r.as_str()));
    let rules: Vec<String> = rules.into_iter().filter(|r| !there(r)).collect();
    if rules.is_empty() {
        return Ok(None);
    }
    let (after, had) = jsonc::add(&before, &DENY, &rules)?;
    // Only the rules are new, whatever the file looks like.
    let mut now = jsonc::parse(&after)?;
    let deny = now["permissions"]["deny"].as_array_mut().context("no list of rules")?;
    deny.retain(|r| !rules.iter().any(|x| r == x.as_str()));
    let mut then = v;
    for (n, key) in DENY.iter().enumerate().skip(had) {
        let empty = if n == 1 { serde_json::json!([]) } else { serde_json::json!({}) };
        match n {
            0 => then[*key] = empty,
            _ => then[DENY[0]][*key] = empty,
        }
    }
    if now != then {
        bail!("its layout is one gm can't edit safely");
    }
    Ok(Some(Change { file, before, after, added: Added { rules, had, new: false } }))
}

fn codex(file: PathBuf) -> Result<Option<Change>> {
    let before = read(&file)?;
    let mut doc: toml_edit::DocumentMut = before.parse()?;
    let had = usize::from(doc.contains_key(POLICY));
    if had == 0 {
        doc[POLICY] = toml_edit::table();
    }
    let t = doc[POLICY].as_table_like_mut().context("`shell_environment_policy` isn't a table")?;
    // Someone who chose what commands get has decided this already.
    let inherits_less = t.get("inherit").and_then(|i| i.as_str()).is_some_and(|i| i != "all");
    if inherits_less || [EXCLUDES, "include_only", "filters", "exclude"].iter().any(|k| t.contains_key(k)) {
        return Ok(None);
    }
    t.insert(EXCLUDES, toml_edit::value(false));
    Ok(Some(Change { file, before, after: doc.to_string(), added: Added { rules: Vec::new(), had, new: false } }))
}

/// `text` without what gm added to it.
fn without(file: &Path, text: &str, added: &Added) -> Result<String> {
    if file.extension().is_some_and(|x| x == "json") {
        jsonc::parse(text)?;
        return jsonc::remove(text, &DENY, &added.rules, added.had);
    }
    let mut doc: toml_edit::DocumentMut = text.parse()?;
    let Some(t) = doc.get_mut(POLICY).and_then(|t| t.as_table_like_mut()) else { return Ok(text.into()) };
    if t.get(EXCLUDES).and_then(|v| v.as_bool()) == Some(false) {
        t.remove(EXCLUDES);
    }
    if added.had == 0 && t.is_empty() {
        doc.remove(POLICY);
    }
    Ok(doc.to_string())
}

/// The lines that differ, as a diff shows them. gm changes one place in a file.
fn diff(before: &str, after: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let top = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[top..].iter().rev().zip(b[top..].iter().rev()).take_while(|(x, y)| x == y).count();
    let mut out = String::new();
    let mut line = |sign: char, l: &str| out.push_str(&format!("    {sign} {l}\n"));
    a[top.saturating_sub(2)..top].iter().for_each(|l| line(' ', l));
    a[top..a.len() - end].iter().for_each(|l| line('-', l));
    b[top..b.len() - end].iter().for_each(|l| line('+', l));
    a[a.len() - end..].iter().take(2).for_each(|l| line(' ', l));
    out
}

fn write(file: &Path, text: &str) -> Result<()> {
    if std::fs::symlink_metadata(file).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!("it is a link, and gm doesn't write through one: make the change in the file it points to");
    }
    Ok(crate::files::write_keeping_mode(file, text.as_bytes())?)
}

/// `gm up`: add the settings to the agents this machine has, after showing them and, unless
/// `yes`, asking.
pub fn protect_from_agents(yes: bool) {
    let ask = || {
        std::io::stdin().is_terminal() && {
            print!("  Add this? [y/N] ");
            let mut answer = String::new();
            std::io::stdout().flush().is_ok()
                && std::io::stdin().read_line(&mut answer).is_ok()
                && matches!(answer.trim(), "y" | "Y" | "yes")
        }
    };
    for (ok, line) in add(&Places::of_this_machine(), |_| yes || ask()) {
        println!("{} {line}", if ok { "✓" } else { "·" });
    }
}

fn add(at: &Places, mut agreed: impl FnMut(&Change) -> bool) -> Vec<(bool, String)> {
    let mut out = Vec::new();
    // Only for agents that are here: gm makes no folder for one that isn't.
    let agents: [(&str, &PathBuf, &str); 2] =
        [("Claude Code", &at.claude, "settings.json"), ("Codex", &at.codex, "config.toml")];
    for (agent, dir, name) in agents.into_iter().filter(|(_, d, _)| d.is_dir()) {
        let file = dir.join(name);
        let made = if name == "settings.json" { claude(file.clone(), at.rules()) } else { codex(file.clone()) };
        let does = match agent {
            "Codex" => "doesn't pass keys and tokens from your shell to its commands",
            _ => "keeps its file tools out of the secrets store",
        };
        let result = made.and_then(|change| {
            let Some(c) = change else { return Ok(None) };
            println!("  {}:\n{}", c.file.display(), diff(&c.before, &c.after).trim_end());
            if !agreed(&c) {
                return Ok(Some(false));
            }
            let new = !c.file.exists();
            write(&c.file, &c.after)?;
            let mut all = at.recorded();
            all.insert(c.file.clone(), Added { new, ..c.added.clone() });
            at.remember(&all).map(|()| Some(true))
        });
        match result {
            Ok(None) => out.push((true, format!("{agent}: {} already has gm's or your own settings", file.display()))),
            Ok(Some(true)) => out.push((true, format!("{agent} {does}, from its next start (gm down undoes it)"))),
            Ok(Some(false)) => {
                out.push((false, format!("{agent}: not changed. `gm up --yes` adds this, so that it {does}")))
            }
            Err(e) => out.push((false, format!("{agent}: {} is left as it is: {e:#}", file.display()))),
        }
    }
    out
}

/// `gm down`: take out what [`protect_from_agents`] added. The files it changed, or why not.
pub fn stop_protecting() -> Vec<(PathBuf, Result<()>)> {
    take_out(&Places::of_this_machine())
}

/// Whether `gm up` changed an agent's settings here.
pub fn protects() -> bool {
    !Places::of_this_machine().recorded().is_empty()
}

fn take_out(at: &Places) -> Vec<(PathBuf, Result<()>)> {
    let mut left = at.recorded();
    let mut out = Vec::new();
    for (file, added) in left.clone() {
        let done = read(&file).and_then(|text| {
            let after = without(&file, &text, &added)?;
            match after.trim() {
                "" | "{}" if added.new => match std::fs::remove_file(&file) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                    _ => Ok(()),
                },
                _ if after == text => Ok(()),
                _ => write(&file, &after),
            }
        });
        if done.is_ok() {
            left.remove(&file);
        }
        out.push((file, done));
    }
    if let Err(e) = at.remember(&left) {
        out.push((at.record(), Err(e)));
    }
    out
}
