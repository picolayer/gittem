//! The `prompt` moment: the files and symbols a prompt names, the notes on them, and the files
//! its words match.

use std::collections::HashSet;

use super::notes::note_item;
use super::{Item, NotesView, list};
use crate::index::CodeIndex;
use crate::notes::Anchor;
use crate::text::hash;

/// Paths, `file:line` and traceback frames written in a text.
pub(super) fn named_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text
        .split(|c: char| c.is_whitespace() || matches!(c, '`' | '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | ','))
    {
        let t = raw.trim_matches(|c: char| matches!(c, '.' | ':' | ';' | '!' | '?'));
        let t = t.split(':').next().unwrap_or(t);
        if t.len() < 4 || t.contains("://") {
            continue;
        }
        let has_ext = t.rsplit_once('.').is_some_and(|(a, e)| {
            !a.is_empty() && (1..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric())
        });
        if (t.contains('/') || has_ext) && !out.iter().any(|x| x == t) {
            out.push(t.trim_start_matches("./").to_string());
        }
    }
    out
}

/// Identifiers a text names as code: in backticks, `CamelCase`, `snake_case`, `Class.method`.
fn named_idents(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |w: &str| {
        let w = w.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_')).trim_end_matches("()");
        if w.len() >= 3 && !out.iter().any(|x| x == w) {
            out.push(w.to_string());
        }
    };
    let mut in_tick = false;
    for part in text.split('`') {
        if in_tick && part.len() <= 80 && !part.contains(' ') {
            push(part);
        }
        in_tick = !in_tick;
    }
    // `name()`: a call, whatever the name looks like.
    for (i, _) in text.match_indices("()") {
        let start = text[..i].rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).map_or(0, |j| j + 1);
        let w = text[start..i].trim_matches('.');
        if w.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
            push(w);
        }
    }
    for w in text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')) {
        let w = w.trim_matches('.');
        if w.contains('/') || w.len() < 4 {
            continue;
        }
        let camel = w.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && w.chars().skip(1).any(|c| c.is_ascii_uppercase())
            && w.chars().any(|c| c.is_ascii_lowercase());
        let snake = w.contains('_') && w.chars().any(|c| c.is_ascii_alphabetic());
        let dotted = w.contains('.')
            && w.split('.').all(|x| !x.is_empty() && x.chars().all(|c| c.is_alphanumeric() || c == '_'))
            && !w.split('.').next_back().is_some_and(|e| e.len() <= 4 && e.chars().all(|c| c.is_ascii_lowercase()));
        if camel || snake || dotted {
            push(w);
        }
    }
    out
}

pub(super) fn prompt(idx: &CodeIndex, notes: &NotesView, text: &str, items: &mut Vec<Item>) {
    let words = text.split_whitespace().count();
    if text.trim().is_empty() {
        return;
    }
    let mut listed: HashSet<String> = HashSet::new();
    // Files it names.
    let mut files = 0;
    for f in named_paths(text) {
        if files == 3 {
            break;
        }
        let path = resolve_path(idx, &f);
        let Some(path) = path else { continue };
        if !listed.insert(path.clone()) {
            continue;
        }
        let syms = idx.symbols_in(&path);
        let lines = idx.file_content(&path).map(|c| c.lines().count()).unwrap_or(0);
        let top: Vec<String> = syms.iter().filter(|s| s.container.is_none()).take(6).map(|s| s.name.clone()).collect();
        items.push(Item {
            key: format!("file:{path}"),
            kind: "file",
            text: format!(
                "`{path}` ({lines} lines){}",
                if top.is_empty() { String::new() } else { format!(": defines {}", list(&top, 6)) }
            ),
            reason: format!("the prompt names `{f}`"),
        });
        files += 1;
    }
    // Symbols it names.
    let mut syms_n = 0;
    let mut named: Vec<(String, String)> = Vec::new(); // (file, qualified name)
    for w in named_idents(text) {
        if syms_n == 5 {
            break;
        }
        let (container, name) = match w.rsplit_once('.') {
            Some((c, n)) => (Some(c.rsplit('.').next().unwrap_or(c).to_string()), n.to_string()),
            None => (None, w.clone()),
        };
        let defs: Vec<crate::index::Symbol> = idx
            .search(&name, 40)
            .into_iter()
            .filter(|s| s.name == name && (container.is_none() || s.container == container))
            .collect();
        let defs: Vec<&crate::index::Symbol> = {
            let code: Vec<&crate::index::Symbol> =
                defs.iter().filter(|s| !crate::impact::is_test_path(&s.path)).collect();
            if code.is_empty() { defs.iter().collect() } else { code }
        };
        if defs.is_empty() {
            continue;
        }
        if defs.len() > 3 {
            // A plain word (`name`, `path`, `version`), or any name in a long pasted text, with
            // many definitions says nothing about where to look: leave it out.
            if w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) || words > 200 {
                continue;
            }
            items.push(Item {
                key: format!("name:{w}"),
                kind: "symbol",
                text: format!(
                    "`{w}` has {} definitions, e.g. {}: name the file to pick one",
                    defs.len(),
                    defs.iter().take(3).map(|s| format!("{}:{}", s.path, s.line)).collect::<Vec<_>>().join(", ")
                ),
                reason: format!("the prompt names `{w}`"),
            });
            syms_n += 1;
            continue;
        }
        let used = idx.files_using(&name).len();
        let text = defs
            .iter()
            .map(|s| {
                format!(
                    "`{}` {} at {}:{}{}",
                    s.qualified(),
                    s.kind,
                    s.path,
                    s.line,
                    s.sig
                        .as_deref()
                        .map(|g| format!(" `{}`", g.chars().take(140).collect::<String>()))
                        .unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        for s in &defs {
            listed.insert(s.path.clone());
            named.push((s.path.clone(), s.qualified()));
        }
        items.push(Item {
            key: format!("name:{w}"),
            kind: "symbol",
            text: format!("{text}; the name appears in {used} files"),
            reason: format!("the prompt names `{w}`"),
        });
        syms_n += 1;
    }
    // Notes on the files and symbols it names: on them or inside them, at most three.
    let mut shown = 0;
    for n in &notes.notes {
        if shown == 3 {
            break;
        }
        let a = n.anchor();
        let on = match (&a, a.file()) {
            (Anchor::Symbol { qual, .. }, Some(f)) => named
                .iter()
                .find(|(nf, nq)| nf == f && (nq == qual || qual.starts_with(&format!("{nq}."))))
                .map(|(_, nq)| format!("on `{nq}`, which the prompt names")),
            (_, Some(f)) if !matches!(a, Anchor::Symbol { .. }) && listed.contains(f) => {
                Some(format!("on `{f}`, which holds code the prompt names"))
            }
            _ => None,
        };
        if let Some(reason) = on {
            items.push(note_item(n, reason));
            shown += 1;
        }
    }
    // Files its words match, when it reads like a task and the best match is exact: a path, a
    // module or a definition the prompt names. A prompt that only shares words with the code gets
    // nothing (tuned on round 2's B3 dev issues and 30 vague prompts: none of those got files).
    if words >= 6 {
        let r = idx.explore(text, &crate::index::ExploreOptions { limit: 6, budget: 0, tests: false });
        let exact: Vec<&str> = r
            .files
            .first()
            .map(|f| f.why.iter().map(String::as_str).filter(|w| !w.starts_with("words:")).take(2).collect())
            .unwrap_or_default();
        let lines: Vec<String> = if exact.is_empty() {
            Vec::new()
        } else {
            r.files
                .iter()
                .filter(|f| !listed.contains(&f.path))
                .take(3)
                .map(|f| {
                    let best: Vec<String> = f
                        .symbols
                        .iter()
                        .take(2)
                        .map(|s| {
                            s.container.as_ref().map(|c| format!("{c}.{}", s.name)).unwrap_or_else(|| s.name.clone())
                        })
                        .collect();
                    format!(
                        "`{}`{}",
                        f.path,
                        if best.is_empty() { String::new() } else { format!(" ({})", best.join(", ")) }
                    )
                })
                .collect()
        };
        if !lines.is_empty() {
            items.push(Item {
                key: format!("explore:{:x}", hash(text)),
                kind: "explore",
                text: format!("Files that match the prompt, best first: {}", lines.join(", ")),
                reason: format!("the best match is exact ({}); the rest rank by text and the dependency graph, not by a model, and may be off. The `explore` tool shows their code", exact.join(", ")),
            });
        }
    }
}

/// A path as written in a prompt, as a file of the index: itself, its end (a traceback from
/// another machine: `/srv/app/models/query.py`), or the one file ending with it (`query.py`).
fn resolve_path(idx: &CodeIndex, f: &str) -> Option<String> {
    let parts: Vec<&str> = f.split('/').filter(|c| !c.is_empty() && *c != ".").collect();
    for k in 0..parts.len() {
        let suffix = parts[k..].join("/");
        if idx.has_file(&suffix) {
            return Some(suffix);
        }
    }
    let tail = format!("/{}", parts.join("/"));
    let hits: Vec<String> =
        idx.file_paths().into_iter().map(|(p, _)| p).filter(|p| p.ends_with(&tail)).take(2).collect();
    if hits.len() == 1 { hits.into_iter().next() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_names_from_a_prompt() {
        let t = "Fix `Batcher.flush` in src/app/ingest/handler.py: it calls retry_policy twice (see File \"/srv/app/models/query.py\", line 12) and QuerySet.bulk_create breaks.";
        let p = named_paths(t);
        assert!(p.contains(&"src/app/ingest/handler.py".to_string()), "{p:?}");
        assert!(p.contains(&"/srv/app/models/query.py".to_string()), "{p:?}");
        let n = named_idents(t);
        for w in ["Batcher.flush", "retry_policy", "QuerySet.bulk_create"] {
            assert!(n.contains(&w.to_string()), "{w} in {n:?}");
        }
        assert!(!n.iter().any(|w| w.ends_with(".py")), "{n:?}");
        // A call names code whatever it looks like; plain words don't.
        let n = named_idents("helper() and obj.save() break; please clean up the code");
        assert_eq!(n, vec!["helper".to_string(), "obj.save".to_string()]);
    }

    /// A plain word in backticks with many definitions (`name`) isn't worth a line; a distinct
    /// name with many is, and a plain one with a single definition is.
    #[test]
    fn a_prompt_skips_common_words_with_many_definitions() {
        let t = std::env::temp_dir().join(format!("gm-ctxprompt-{}", uuid::Uuid::new_v4()));
        for i in 0..5 {
            let d = t.join(format!("pkg{i}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("m.py"), "def name():\n    return 1\n\n\ndef load_rows():\n    return 2\n").unwrap();
        }
        std::fs::write(t.join("only.py"), "def sha():\n    return 3\n").unwrap();
        let idx = CodeIndex::build(&t).unwrap();
        let mut items = Vec::new();
        prompt(&idx, &NotesView::default(), "Check the `name` field, the `sha` and `load_rows`", &mut items);
        let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
        assert!(!texts.iter().any(|x| x.starts_with("`name`")), "{texts:?}");
        assert!(texts.iter().any(|x| x.starts_with("`load_rows` has 5 definitions")), "{texts:?}");
        assert!(texts.iter().any(|x| x.starts_with("`sha` function at only.py")), "{texts:?}");
        let _ = std::fs::remove_dir_all(&t);
    }
}
