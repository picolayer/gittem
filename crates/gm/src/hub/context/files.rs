//! The `read` and `edit` moments: before a file is read or changed, whether it is generated, the
//! notes and docs on it, who uses what the edit touches, the rules that cover it and its history.

use std::path::Path;

use super::notes::note_items;
use super::{Here, Hub, Item, Project, Touched, count, count_verb, generated, list};
use crate::index::CodeIndex;

/// A folder holds at most this many files for a doc naming it to count as naming a file in it.
const DOC_FOLDER_FILES: usize = 40;

fn docs_item(hub: &Hub, p: &Project, idx: &CodeIndex, rel: &str, items: &mut Vec<Item>) {
    let small = |f: &str| idx.files_in(f, DOC_FOLDER_FILES) <= DOC_FOLDER_FILES;
    let docs = hub.context.docs(p, idx).naming_where(rel, small);
    if docs.is_empty() {
        return;
    }
    let n = docs.len();
    let shown: Vec<String> = docs
        .iter()
        .take(4)
        .map(|(d, lines)| {
            format!(
                "`{d}` (line{} {})",
                if lines.len() > 1 { "s" } else { "" },
                lines.iter().take(3).map(|l| l.to_string()).collect::<Vec<_>>().join(", ")
            )
        })
        .collect();
    items.push(Item {
        key: format!("docs:{rel}"),
        kind: "docs",
        text: format!(
            "{} name{} `{rel}`: {}{}",
            if n == 1 { "One doc".to_string() } else { format!("{n} docs") },
            if n == 1 { "s" } else { "" },
            shown.join(", "),
            if n > 4 { format!(" and {} more", n - 4) } else { String::new() }
        ),
        reason: "these docs describe this file; keep them true if you change what they say".into(),
    });
}

pub(super) fn read(here: Here, rel: &str, items: &mut Vec<Item>) {
    let Here { hub, p, idx, root } = here;
    if let Some((line, _)) = generated(root, rel) {
        items.push(Item {
            key: format!("generated:{rel}"),
            kind: "generated",
            text: format!("`{rel}` is generated: \"{line}\""),
            reason: "change what it's generated from, not this file".into(),
        });
    }
    note_items(&hub.context.notes(idx, root), rel, &[], items);
    docs_item(hub, p, idx, rel, items);
}

/// Who uses a symbol the edit touches: files that import its file, then, for a method (called
/// through instances, so imports say nothing), files that use the name.
pub(super) struct Users {
    pub(super) name: String,
    pub(super) method: bool,
    pub(super) linked: Vec<String>,
    pub(super) by_name: Vec<String>,
    pub(super) uses: usize,
}

pub(super) fn users_of(idx: &CodeIndex, rel: &str, t: &Touched) -> Option<Users> {
    let i = idx.symbol_at(rel, &t.name, t.container.as_deref()).or_else(|| idx.symbol_at(rel, &t.name, None))?;
    let s = idx.sym(i);
    let method = s.container.is_some() && matches!(s.kind.as_str(), "method" | "function" | "property");
    let (refs, total, unlinked) = idx.references(i, 500, method);
    let mut u = Users {
        name: s.qualified(),
        method,
        linked: vec![],
        by_name: vec![],
        uses: total - if method { 0 } else { unlinked },
    };
    for r in &refs {
        if r.path == rel {
            continue;
        }
        // Only an import says a file uses this symbol; where imports aren't resolved, a use is a
        // name match.
        let bucket = if r.linked == Some(true) { &mut u.linked } else { &mut u.by_name };
        if !bucket.contains(&r.path) {
            bucket.push(r.path.clone());
        }
    }
    u.by_name.retain(|f| !u.linked.contains(f));
    Some(u)
}

pub(super) fn edit(
    here: Here,
    rel: &str,
    touched: &[Touched],
    history: Option<&crate::history::History>,
    items: &mut Vec<Item>,
) -> Option<String> {
    let Here { hub, p, idx, root } = here;
    if let Some((line, do_not_edit)) = generated(root, rel) {
        if do_not_edit {
            return Some(format!(
                "`{rel}` is generated and says not to edit it (\"{line}\"). Change what it's generated from and run its generator instead. If it really must be edited by hand, ask the user."
            ));
        }
        items.push(Item {
            key: format!("generated:{rel}"),
            kind: "generated",
            text: format!("`{rel}` is generated: \"{line}\""),
            reason: "an edit here is lost the next time it's generated".into(),
        });
    }
    let quals: Vec<String> = touched
        .iter()
        .map(|t| match &t.container {
            Some(c) if c != &t.name => format!("{c}.{}", t.name),
            _ => t.name.clone(),
        })
        .collect();
    note_items(&hub.context.notes(idx, root), rel, &quals, items);
    let mut any = false;
    for t in touched.iter().take(3) {
        let Some(u) = users_of(idx, rel, t) else { continue };
        any = true;
        let q = &u.name;
        let text = match (u.linked.is_empty(), u.by_name.is_empty()) {
            (true, true) => continue,
            (false, _) => format!(
                "`{q}` is used in {} other file{} that import{} it: {}{}",
                u.linked.len(),
                if u.linked.len() == 1 { "" } else { "s" },
                if u.linked.len() == 1 { "s" } else { "" },
                list(&u.linked, 5),
                if u.by_name.is_empty() {
                    String::new()
                } else {
                    format!("; {} more use a method of that name", u.by_name.len())
                }
            ),
            (true, false) => format!(
                "{} a method named `{}` (matched by name, through instances): {}",
                count_verb(u.by_name.len(), "file", "calls", "call"),
                t.name,
                list(&u.by_name, 5)
            ),
        };
        items.push(Item {
            key: format!("users:{rel}#{q}"),
            kind: "users",
            text,
            reason: format!(
                "you're editing `{q}`; `find_references` lists each use{}",
                if u.method { ", checked by a language server where one runs" } else { "" }
            ),
        });
        let _ = u.uses;
    }
    if !any {
        let deps = idx.dependents(rel);
        if !deps.is_empty() {
            let deps: Vec<String> = deps.into_iter().map(String::from).collect();
            items.push(Item {
                key: format!("dependents:{rel}"),
                kind: "users",
                text: format!("`{rel}` is imported by {}: {}", count(deps.len(), "file"), list(&deps, 5)),
                reason: "you're editing this file".into(),
            });
        }
    }
    let rules: Vec<String> = crate::checks::load(root)
        .checks
        .iter()
        // Rules that name paths: one with none (a repo-wide command, a file each folder needs) says
        // nothing about this file.
        .filter(|c| !c.paths.is_empty() && c.applies_to(rel))
        .map(|c| format!("`{}` ({}): {}", c.id, c.severity, c.message.as_deref().unwrap_or(&c.description)))
        .collect();
    if !rules.is_empty() {
        let n = rules.len();
        items.push(Item {
            key: format!("rules:{rel}"),
            kind: "rules",
            text: format!(
                "{n} enforced rule{} cover{} `{rel}`: {}",
                if n == 1 { "" } else { "s" },
                if n == 1 { "s" } else { "" },
                rules.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
            ),
            reason: "`gm check` enforces these in CI".into(),
        });
    }
    if let Some(h) = history {
        history_items(h, idx, root, rel, &quals, items);
    }
    docs_item(hub, p, idx, rel, items);
    None
}

/// The files that usually change with this one, and who commits to it most (X10).
fn history_items(
    h: &crate::history::History,
    idx: &CodeIndex,
    root: &Path,
    rel: &str,
    quals: &[String],
    items: &mut Vec<Item>,
) {
    // A revert that changed what's being edited: the change it undid, and why.
    for (r, funcs) in h.reverts_of(rel, quals).into_iter().take(2) {
        let short = &r.commit[..r.commit.len().min(10)];
        // Django names the ticket the undone change caused in the revert's own subject.
        let what = match &r.reverted {
            Some(s) if r.subject.contains(" -- ") => format!("\"{s}\" (the revert: \"{}\")", r.subject),
            Some(s) => format!("\"{s}\""),
            None => format!("\"{}\"", r.subject),
        };
        let why = r.reason.as_deref().map(|x| format!(" Why: \"{x}\"")).unwrap_or_default();
        items.push(Item {
            key: format!("revert:{}:{rel}", r.commit),
            kind: "lesson",
            text: format!("A change to `{}` was reverted on {} ({short}, {}): {what}.{why}", funcs.join("`, `"), r.date, r.author),
            reason: "a revert in the last year touched the code you're editing: check you aren't making the same change again; `why` shows its history".into(),
        });
    }
    let total = h.touches(rel);
    let partners: Vec<String> = h
        .partners(rel)
        .into_iter()
        .filter(|(f, _)| idx.has_file(f) || root.join(f).exists())
        .take(3)
        .map(|(f, n)| format!("`{f}` ({n} of {total} commits)"))
        .collect();
    if !partners.is_empty() {
        items.push(Item {
            key: format!("cochange:{rel}"),
            kind: "history",
            text: format!("Files that usually change with `{rel}`: {}", partners.join(", ")),
            reason: format!("from the last {} commits; a change here often needs them too", h.commits),
        });
    }
    let owners: Vec<(&str, u32)> = h.owners(rel).into_iter().take(3).collect();
    if !owners.is_empty() && !(owners.len() == 1 && h.me.as_deref() == Some(owners[0].0)) {
        items.push(Item {
            key: format!("owners:{rel}"),
            kind: "history",
            text: format!(
                "Most commits to `{rel}` in the year up to its last commit: {}",
                owners.iter().map(|(a, n)| format!("{a} ({n})")).collect::<Vec<_>>().join(", ")
            ),
            reason: "who to ask about it, or to ask for a review of a risky change".into(),
        });
    }
}
