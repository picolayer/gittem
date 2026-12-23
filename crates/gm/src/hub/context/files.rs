//! The `read` and `edit` moments: before a file is read or changed, whether it is generated, the
//! notes and docs on it, who uses what the edit touches, the rules that cover it and its history.

use std::path::Path;

use super::notes::{entity_notes, note_items, pattern_notes};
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
    let notes = hub.context.notes(idx, root);
    note_items(&notes, rel, &[], items);
    entity_notes(hub, &notes, root, rel, &[], items);
    pattern_notes(&notes, (idx, root), rel, &[], items);
    docs_item(hub, p, idx, rel, items);
}

/// Who uses a symbol the edit touches: files that import its file, then, for a method (called
/// through instances, so imports say nothing), files that use the name.
pub(super) struct Users {
    pub(super) name: String,
    pub(super) method: bool,
    pub(super) linked: Vec<String>,
    pub(super) by_name: Vec<String>,
}

pub(super) fn users_of(idx: &CodeIndex, rel: &str, t: &Touched) -> Option<Users> {
    let i = idx.symbol_at(rel, &t.name, t.container.as_deref()).or_else(|| idx.symbol_at(rel, &t.name, None))?;
    let s = idx.sym(i);
    let method = s.container.is_some() && matches!(s.kind.as_str(), "method" | "function" | "property");
    let (refs, _, _) = idx.references(i, 500, method);
    let mut u = Users { name: s.qualified(), method, linked: vec![], by_name: vec![] };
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

/// The repository's own agent rules for a file about to be read or edited: rule files scoped to
/// its path, and the instruction files of the folders holding it. Each once per session. Files the
/// agent loads on its own for that path are left to it.
pub(super) fn agent_rules(idx: &CodeIndex, root: &Path, rel: &str, agent: Option<&str>, items: &mut Vec<Item>) {
    if !super::settings(root).agent_rules {
        return;
    }
    let files = || idx.file_paths().into_iter().map(|(p, _)| p).collect::<Vec<_>>();
    // The most specific first; broader ones come with a later file.
    let rules = crate::rules::applying_to(root, rel, &files).into_iter().filter(|r| !loads_itself(agent, &r.file));
    for r in rules.take(3) {
        let first = r
            .rules
            .iter()
            .take(2)
            .map(|x| format!("\"{}\"", x.chars().take(160).collect::<String>()))
            .collect::<Vec<_>>()
            .join("; ");
        let about = r.about.chars().take(120).collect::<String>();
        items.push(Item {
            key: format!("agent-rules:{}", r.file),
            kind: "rules",
            // Without the file's path: an item whose text changed is given again.
            text: format!(
                "`{}` has this repository's rules for this file{}{}. Read it before changing the file",
                r.file,
                if about.is_empty() { String::new() } else { format!(" ({about})") },
                if first.is_empty() { String::new() } else { format!(", among them: {first}") },
            ),
            reason: format!("{}; agents that don't load it on their own miss it", r.why),
        });
    }
}

/// Whether `agent` loads the rule file `file` on its own when it works on a file it covers: Claude
/// Code reads path-scoped `.claude/rules` and the `CLAUDE.md` of the folders it reads in.
fn loads_itself(agent: Option<&str>, file: &str) -> bool {
    match agent {
        Some("Claude Code") => file.starts_with(".claude/rules/") || file.ends_with("/CLAUDE.md"),
        Some("Gemini CLI") => file.ends_with("/GEMINI.md"),
        _ => false,
    }
}

/// Who imports a file, saying what is counted: the files that import it directly, and those that
/// import it through a package file. Where imports don't resolve, the files that use the names it
/// defines, said to be matched by name.
fn importers_text(idx: &CodeIndex, rel: &str) -> Option<String> {
    match idx.importers(rel) {
        Some(imp) => {
            let direct: Vec<String> = imp.direct.iter().map(|d| d.to_string()).collect();
            let mut via: Vec<&str> = imp.through.iter().flat_map(|(_, v)| v.iter().copied()).collect();
            via.sort_unstable();
            via.dedup();
            if direct.is_empty() {
                return None;
            }
            let packages: Vec<String> = imp.through.iter().map(|(b, _)| b.to_string()).collect();
            Some(format!(
                "`{rel}` is imported directly by {}: {}{}",
                count(direct.len(), "file"),
                list(&direct, 5),
                if via.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; {} it through {}",
                        count_verb(via.len(), "more file", "imports", "import"),
                        list(&packages, 2)
                    )
                }
            ))
        }
        None => {
            let deps: Vec<String> = idx.dependents(rel).into_iter().map(String::from).collect();
            (!deps.is_empty()).then(|| {
                format!(
                    "{} names that `{rel}` defines (matched by name; this language's imports aren't resolved): {}",
                    count_verb(deps.len(), "file", "uses", "use"),
                    list(&deps, 5)
                )
            })
        }
    }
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
            let writer = crate::generate::edited::writer(root, rel).map(|w| format!(" Here {w}.")).unwrap_or_default();
            return Some(format!(
                "`{rel}` is generated and says not to edit it (\"{line}\"). Change what it's generated from and run its generator instead.{writer} If it really must be edited by hand, ask the user."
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
    let notes = hub.context.notes(idx, root);
    note_items(&notes, rel, &quals, items);
    entity_notes(hub, &notes, root, rel, &quals, items);
    pattern_notes(&notes, (idx, root), rel, &quals, items);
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
    }
    if !any && let Some(text) = importers_text(idx, rel) {
        items.push(Item {
            key: format!("dependents:{rel}"),
            kind: "users",
            text,
            reason: "you're editing this file".into(),
        });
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

#[cfg(test)]
mod tests {
    use super::{agent_rules, importers_text};

    #[test]
    fn tells_an_agent_the_repositorys_rules_for_a_file() {
        let d = std::env::temp_dir().join(format!("gm-agentrules-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(d.join(".claude/rules")).unwrap();
        std::fs::write(
            d.join(".claude/rules/payments.md"),
            "---\npaths:\n  - \"services/payments/**\"\n---\n# Payments\n\n- Keep amounts in integer cents.\n",
        )
        .unwrap();
        let idx = crate::index::CodeIndex::build(&d).unwrap();
        let told_to = |rel: &str, agent: Option<&str>| {
            let mut items = Vec::new();
            agent_rules(&idx, &d, rel, agent, &mut items);
            items
        };
        let told = |rel: &str| told_to(rel, None);
        let items = told("services/payments/read.py");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].key, "agent-rules:.claude/rules/payments.md");
        assert_eq!(
            items[0].text,
            "`.claude/rules/payments.md` has this repository's rules for this file (Payments), among them: \"Keep amounts in integer cents.\". Read it before changing the file"
        );
        assert_eq!(
            items[0].reason,
            "its paths (services/payments/**) match; agents that don't load it on their own miss it"
        );
        assert_eq!(told("services/payments/write.py")[0].text, items[0].text, "the same item for every file it covers");
        assert!(told("services/other/read.py").is_empty());
        assert!(told_to("services/payments/read.py", Some("Claude Code")).is_empty(), "Claude Code loads it itself");
        assert_eq!(told_to("services/payments/read.py", Some("Codex")).len(), 1);
        std::fs::create_dir_all(d.join(".gittem")).unwrap();
        std::fs::write(d.join(".gittem/project.yaml"), "context:\n  agent_rules: false\n").unwrap();
        assert!(told("services/payments/read.py").is_empty(), "turned off");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn says_what_an_importer_count_counts() {
        let d = std::env::temp_dir().join(format!("gm-importers-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        w("pkg/auth/service.py", "def login_user(name):\n    return name\n");
        w("pkg/auth/__init__.py", "from pkg.auth.service import login_user\n");
        w("app/direct.py", "from pkg.auth.service import login_user\n\nlogin_user('a')\n");
        w("app/via_package.py", "from pkg.auth import login_user\n\nlogin_user('b')\n");
        w("app/by_name.py", "def go(x):\n    return x.login_user('c')\n");
        w("README.md", "Call `login_user` to sign in.\n");
        w("lib/tool.go", "package lib\n\nfunc HelperThing() int {\n\treturn 1\n}\n");
        w("cmd/use.go", "package main\n\nimport \"example.com/x/lib\"\n\nfunc main() {\n\tlib.HelperThing()\n}\n");
        let idx = crate::index::CodeIndex::build(&d).unwrap();
        let text = importers_text(&idx, "pkg/auth/service.py").unwrap();
        assert_eq!(
            text,
            "`pkg/auth/service.py` is imported directly by 2 files: `app/direct.py`, `pkg/auth/__init__.py`; 1 more file imports it through `pkg/auth/__init__.py`"
        );
        // Where imports don't resolve, the count says it is by name.
        let go = importers_text(&idx, "lib/tool.go").unwrap_or_default();
        assert_eq!(
            go,
            "1 file uses names that `lib/tool.go` defines (matched by name; this language's imports aren't resolved): `cmd/use.go`"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
