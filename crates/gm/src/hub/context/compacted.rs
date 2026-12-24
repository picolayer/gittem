//! The `compacted` moment: the agent's context was just summarized. The summary keeps what the
//! conversation said; this says what is true now, in a few lines: the branch, the files the
//! session edited, what still fails, the notes on those files and what it was told about failed
//! commands (said once in a session, so it wouldn't be said again). What it knew of the code
//! itself comes back as it reads and edits.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{Here, Item, Request, count, list};
use crate::git;

/// Notes named, at most: the rest come as their files are read.
const NOTES: usize = 5;

/// `edits`: the files the session edited in this checkout. `elsewhere`: it edited others too.
pub(super) fn compacted(
    here: Here,
    req: &Request,
    edits: &HashMap<PathBuf, u64>,
    elsewhere: bool,
    items: &mut Vec<Item>,
) {
    let Here { hub, idx, root, .. } = here;
    let mut unwanted: Vec<String> = vec![];
    let (mut edited, mut told, mut hints, mut failing, mut last, mut tests_at, mut edited_at) =
        (vec![], vec![], vec![], vec![], None, 0, 0);
    if let Some(s) = req.session.as_deref().filter(|s| !s.is_empty())
        && let Some(ss) = hub.context.sessions.lock().unwrap().get(s)
    {
        edited_at = edits.values().max().copied().unwrap_or(0);
        edited = newest_first(edits, root);
        told = ss.given.keys().filter_map(|k| k.strip_prefix("note:").map(String::from)).collect();
        // What the agent called irrelevant or wrong isn't said again.
        hints = ss
            .failed_hints
            .iter()
            .rev()
            .filter(|(_, t)| !ss.held_back.holds_text(t))
            .take(3)
            .map(|(_, t)| t.clone())
            .collect();
        unwanted = ss.held_back.of("note:");
        failing = crate::cmdfail::seen::still(&ss.failing);
        last = ss.last_run.clone();
        tests_at = ss.tested_at(root);
    }
    // The work is in another checkout: this one's branch says nothing about it.
    if !(edited.is_empty() && elsewhere) {
        let changed = where_(root, &edited, items);
        if edited.is_empty() {
            edited = changed;
        }
    }

    let red = last.as_ref().filter(|r| !r.failed.is_empty());
    if let Some(r) = red {
        let since = if edited_at > r.at.max(tests_at) { "; files were edited since" } else { "" };
        items.push(Item {
            key: "last-run".into(),
            kind: "tests",
            text: format!("The last test run (`{}`) failed: {}{since}.", short(&r.cmd), list(&r.failed, 5)),
            reason: format!("run {}, and no run after it passed", crate::testruns::ago(r.at)),
        });
    }
    failing.retain(|c| red.is_none_or(|r| r.cmd.trim() != c));
    if !failing.is_empty() {
        items.push(Item {
            key: "still-failing".into(),
            kind: "tests",
            text: format!("Failed, and not run to success since: {}.", list(&failing, 3)),
            reason: "commands this session ran".into(),
        });
    }

    let v = hub.context.notes(idx, root);
    let stale = super::notes::stale_notes(idx, root, &v, &edited, None);
    let looks = |id: &str| stale.iter().any(|(n, _)| n.id == id);
    let mut notes: Vec<_> = v
        .notes
        .iter()
        .filter(|n| looks(&n.id) || !unwanted.contains(&n.id))
        .filter(|n| looks(&n.id) || told.contains(&n.id) || edited.iter().any(|f| n.anchor().file() == Some(f)))
        .collect();
    notes.sort_by_key(|n| (!looks(&n.id), !edited.iter().any(|f| n.anchor().file() == Some(f)), n.id.clone()));
    if !notes.is_empty() {
        let lines: Vec<String> = notes
            .iter()
            .take(NOTES)
            .map(|n| {
                let look = if looks(&n.id) { ", needs a look: its code changed" } else { "" };
                format!("  - `{}` ({}{look}): {}", n.front.anchor, n.front.kind, short(&n.title()))
            })
            .collect();
        let more = notes.len().saturating_sub(NOTES);
        let more = if more > 0 { format!("\n  - and {more} more") } else { String::new() };
        items.push(Item {
            key: "notes-here".into(),
            kind: "note",
            text: format!("Notes on this work:\n{}{more}\n ", lines.join("\n")).trim_end().to_string(),
            reason: "in `.gittem/notes/`; each comes whole when you next read or edit its code".into(),
        });
    }
    for (i, h) in hints.into_iter().enumerate() {
        items.push(Item {
            key: format!("told:{i}"),
            kind: "told",
            text: h,
            reason: "said earlier in this session, about a command that failed".into(),
        });
    }
}

/// Where the session's work in another checkout than its own stands.
pub(super) fn there(root: &Path, edits: &HashMap<PathBuf, u64>, items: &mut Vec<Item>) {
    let mut said = Vec::new();
    where_(root, &newest_first(edits, root), &mut said);
    super::place::name(&mut said, root);
    items.extend(said);
}

fn newest_first(edits: &HashMap<PathBuf, u64>, root: &Path) -> Vec<String> {
    let rel = |f: &Path| f.strip_prefix(root).ok().map(|r| r.to_string_lossy().into_owned());
    let mut files: Vec<(u64, String)> = edits.iter().filter_map(|(f, t)| Some((*t, rel(f)?))).collect();
    files.sort_by(|a, b| b.cmp(a));
    files.into_iter().map(|(_, f)| f).collect()
}

/// The branch and the files changed on it, which it returns.
fn where_(root: &Path, edited: &[String], items: &mut Vec<Item>) -> Vec<String> {
    let branch = git::read_trimmed(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let base = crate::checks::resolve_base(root, None, None);
    let changed = crate::checks::changed_files(root, &base).unwrap_or_default();
    // Nothing done yet: the start of the session has nothing to add to the summary.
    if edited.is_empty() && changed.is_empty() {
        return changed;
    }
    let open = git::read(root, &["status", "--porcelain"]).map_or(0, |s| s.lines().count());
    let on = branch.map_or("Detached HEAD".into(), |b| format!("Branch `{b}`"));
    let against = base.base.as_deref().map(|b| format!(" against `{b}`")).unwrap_or_default();
    let mut text = format!("{on}: {} changed{against}, {open} not committed.", count(changed.len(), "file"));
    if !edited.is_empty() {
        text.push_str(&format!(" This session edited {}.", list(edited, 8)));
    } else {
        text.push_str(&format!(" Changed: {}.", list(&changed, 8)));
    }
    items.push(Item { key: "task".into(), kind: "where", text, reason: "read from git just now".into() });
    changed
}

/// One line, short enough to list.
fn short(s: &str) -> String {
    let line = s.lines().next().unwrap_or("").trim();
    match line.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Hub, answer};
    use super::*;

    #[test]
    fn says_where_the_work_stands() {
        let t = std::env::temp_dir().join(format!("gm-compacted-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join(".gittem/notes")).unwrap();
        std::fs::write(t.join("books.py"), "def price(b):\n    return b.cost\n").unwrap();
        std::fs::write(t.join("loans.py"), "def due(l):\n    return l.day\n").unwrap();
        let note = "---\nanchor: books.py\nkind: rule\n---\nPrices are in cents.\n\nMore about it.\n";
        std::fs::write(t.join(".gittem/notes/cents.md"), note).unwrap();
        crate::git::run(&t, &["init", "-q", "-b", "main"]).unwrap();
        crate::git::run(&t, &["add", "-A"]).unwrap();
        crate::git::run(&t, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-qm", "init"]).unwrap();
        crate::git::run(&t, &["checkout", "-qb", "prices"]).unwrap();
        let hub = Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(t.to_str().unwrap(), None, true).unwrap();
        hub.reindex_project(&p).unwrap();
        let base = Request { session: Some("s".into()), cwd: Some(t.to_string_lossy().into()), ..Default::default() };
        let ask = |r: Request| answer(&hub, &r).text;
        let compacted = || Request { moment: "compacted".into(), reset: true, ..base.clone() };
        assert_eq!(ask(compacted()), "", "nothing done yet, nothing to say");

        std::fs::write(t.join("books.py"), "def price(b):\n    return b.cost * 2\n").unwrap();
        let file = t.join("books.py").to_string_lossy().into_owned();
        ask(Request { moment: "edited".into(), path: Some(file.clone()), ..base.clone() });
        let failed = |moment: &str, c: &str, o: &str| {
            ask(Request {
                moment: moment.into(),
                command: Some(c.into()),
                output: Some(o.into()),
                failed: Some(true),
                ..base.clone()
            })
        };
        failed("failed", "make seed", "error: relation \"books\" does not exist");
        failed("tested", "pytest", "FAILED test_books.py::test_price - assert 2 == 1\n1 failed in 0.10s\n");
        let said = ask(compacted());
        for part in [
            "Branch `prices`: 1 file changed",
            "This session edited `books.py`",
            "The last test run (`pytest`) failed: `test_books.py::test_price`",
            "`make seed`",
            "`books.py` (rule): Prices are in cents.",
        ] {
            assert!(said.contains(part), "{part} in {said}");
        }
        assert!(!said.contains("More about it") && said.len() < 1500, "{said}");
        // It starts over: the note comes whole again with its file.
        let read = ask(Request { moment: "read".into(), path: Some(file), ..base.clone() });
        assert!(read.contains("More about it"), "{read}");
        // What the agent called irrelevant isn't named after the next one.
        assert!(hub.context.hold_back("s", "note:cents", false));
        let said = ask(compacted());
        assert!(said.contains("Branch `prices`") && !said.contains("Prices are in cents."), "{said}");
        std::fs::remove_dir_all(&t).unwrap();
    }
}
