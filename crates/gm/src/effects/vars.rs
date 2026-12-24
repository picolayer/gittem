//! What a command line doesn't say: a name that holds a variable set somewhere else, or another
//! command's output, is said to be unknown.

use super::Effect;
use crate::text::{OUTPUT, VAR};

/// Known in every shell of the same person.
const EVERYWHERE: &[&str] = &["HOME", "USER", "TMPDIR", "GOPATH"];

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
    if [Some(e.what.as_str()), e.undo.as_deref()].into_iter().flatten().any(|t| t.contains(OUTPUT)) {
        names.push(format!("`{OUTPUT}`"));
    }
    if !names.is_empty() {
        e.undo = None;
        e.what.push_str(&format!(" ({}: set elsewhere, value not known)", names.join(", ")));
    }
    e
}
