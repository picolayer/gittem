//! Shell variables in a command line: the ones it sets itself are filled in, so an effect names
//! what was made; one set somewhere else is said to be unknown.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::Effect;
use crate::text::{ShellCommand, is_assignment};

/// `$NAME`, `${NAME}`, `${NAME:-x}` or `$1`.
static VAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$(?:\{([A-Za-z_]\w*)([^}]*)\}|([A-Za-z_]\w*|\d+))").unwrap());

/// Known in every shell of the same person.
const EVERYWHERE: &[&str] = &["HOME", "USER", "TMPDIR", "GOPATH"];

/// The commands with the variables that the ones before set filled in: `L=a.plist; launchctl load
/// "$L"` loads `a.plist`. A value from another command (`$(…)`) stays a variable.
pub(super) fn expand(mut commands: Vec<ShellCommand>) -> Vec<ShellCommand> {
    let mut known: HashMap<String, String> = HashMap::new();
    for c in &mut commands {
        if !known.is_empty() {
            for w in c.words.iter_mut().filter(|w| w.contains('$')) {
                *w = VAR
                    .replace_all(w, |m: &Captures| {
                        let plain = m.get(2).is_none_or(|rest| rest.is_empty());
                        let name = m.get(1).or_else(|| m.get(3)).map_or("", |n| n.as_str());
                        known.get(name).filter(|_| plain).cloned().unwrap_or_else(|| m[0].to_string())
                    })
                    .into_owned();
            }
        }
        let words = match c.words.first().map(String::as_str) {
            Some("export" | "local" | "readonly") => &c.words[1..],
            _ => &c.words[..],
        };
        if words.iter().all(|w| is_assignment(w)) {
            for (k, v) in words.iter().filter_map(|w| w.split_once('=')) {
                if v.contains(['$', '`']) {
                    known.remove(k);
                } else {
                    known.insert(k.into(), v.into());
                }
            }
        }
    }
    commands
}

/// An effect whose name holds a variable set outside the command line says so, and offers no
/// undo: the variable means nothing in another shell.
pub(super) fn unknown(mut e: Effect) -> Effect {
    // A background effect's text is its command line, and its process is found by it.
    if e.kind == "background" {
        return e;
    }
    let mut names: Vec<String> = Vec::new();
    for text in [Some(e.what.as_str()), e.undo.as_deref()].into_iter().flatten() {
        for m in VAR.captures_iter(text) {
            let name = m.get(1).or_else(|| m.get(3)).map_or("", |n| n.as_str());
            let shown = format!("`${name}`");
            if !EVERYWHERE.contains(&name) && !names.contains(&shown) {
                names.push(shown);
            }
        }
    }
    if !names.is_empty() {
        e.undo = None;
        e.what.push_str(&format!(" ({}: set elsewhere, value not known)", names.join(", ")));
    }
    e
}
