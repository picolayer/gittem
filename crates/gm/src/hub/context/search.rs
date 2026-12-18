//! The `search` moment: when a search names code the index defines, where it is, what uses it
//! and the notes on it.

use std::path::Path;

use super::files::users_of;
use super::notes::note_item;
use super::{Hub, Item, Touched, count, count_verb, list};
use crate::index::CodeIndex;
use crate::notes::Anchor;

/// A search the agent runs (X5): when its pattern names code the index defines, where that is,
/// what uses it and the notes on it, next to the matching lines. A pattern that names no
/// definition, or a name with more than three, adds nothing: the search answers that best.
pub(super) fn search(hub: &Hub, idx: &CodeIndex, root: &Path, pattern: &str, items: &mut Vec<Item>) {
    let names = pattern_names(pattern);
    if names.is_empty() {
        return;
    }
    let notes = hub.context.notes(idx, root);
    let mut shown = 0;
    for (container, name) in names {
        if shown == 2 {
            break;
        }
        let defs: Vec<crate::index::Symbol> = idx
            .search(&name, 40)
            .into_iter()
            .filter(|s| s.name == name && (container.is_none() || s.container == container))
            .collect();
        let code: Vec<&crate::index::Symbol> = defs.iter().filter(|s| !crate::impact::is_test_path(&s.path)).collect();
        let defs: Vec<&crate::index::Symbol> = if code.is_empty() { defs.iter().collect() } else { code };
        if defs.is_empty() || defs.len() > 3 {
            continue;
        }
        for s in defs.iter().take(2) {
            let q = s.qualified();
            let at = format!(
                "`{q}` {} at {}:{}{}",
                s.kind,
                s.path,
                s.line,
                s.sig.as_deref().map(|g| format!(" `{}`", g.chars().take(140).collect::<String>())).unwrap_or_default()
            );
            let users = users_of(idx, &s.path, &Touched { name: s.name.clone(), container: s.container.clone() });
            let used = match &users {
                Some(u) if !u.linked.is_empty() => format!(
                    "; used in {} that import{} it: {}{}",
                    count(u.linked.len(), "other file"),
                    if u.linked.len() == 1 { "s" } else { "" },
                    list(&u.linked, 5),
                    if u.by_name.is_empty() {
                        String::new()
                    } else {
                        format!(", and by the name `{}` in {}", s.name, count(u.by_name.len(), "more file"))
                    }
                ),
                Some(u) if !u.by_name.is_empty() => format!(
                    "; {} by name: {}",
                    count_verb(u.by_name.len(), "file", "uses it", "use it"),
                    list(&u.by_name, 5)
                ),
                _ => "; no other file uses it".into(),
            };
            items.push(Item {
                key: format!("search:{}#{q}", s.path),
                kind: "symbol",
                text: format!("{at}{used}"),
                reason: format!(
                    "the search is for `{name}`; `find_references` lists each use{}",
                    if users.as_ref().is_some_and(|u| u.method) {
                        ", checked by a language server where one runs"
                    } else {
                        ""
                    }
                ),
            });
            for n in &notes.notes {
                if let (Anchor::Symbol { qual, .. }, Some(f)) = (&n.anchor(), n.anchor().file())
                    && f == s.path
                    && (qual == &q || qual.starts_with(&format!("{q}.")))
                {
                    items.push(note_item(n, format!("on `{q}`, which the search is for")));
                }
            }
        }
        shown += 1;
    }
}

/// The code names a search pattern holds, in order: `def flush\(` → flush, `Batcher\.flush` →
/// (Batcher, flush). Regex escapes and the words around a definition (def, class, fn…) are dropped.
fn pattern_names(pattern: &str) -> Vec<(Option<String>, String)> {
    const SKIP: &[&str] = &[
        "def",
        "class",
        "fn",
        "func",
        "function",
        "struct",
        "enum",
        "trait",
        "impl",
        "type",
        "interface",
        "import",
        "from",
        "return",
        "const",
        "let",
        "var",
        "pub",
        "async",
        "await",
        "self",
        "this",
        "new",
        "export",
        "static",
        "public",
        "private",
        "protected",
        "void",
        "mod",
        "use",
        "TODO",
        "FIXME",
    ];
    // `\s`, `\b`, `\w` and friends are classes, not letters; `\.` and `\(` are the character.
    let mut clean = String::with_capacity(pattern.len());
    let mut it = pattern.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some(e) if e.is_ascii_alphabetic() => clean.push(' '),
                Some(e) => clean.push(e),
                None => {}
            }
        } else {
            clean.push(c);
        }
    }
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    // A search for a phrase (`name the file to pick one`) is for text: its plain words aren't
    // code names, though `retry_policy` or `QuerySet` in it are.
    let phrase = clean.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).count() >= 3;
    for w in clean.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '-')) {
        if phrase && !w.contains('.') && w.chars().all(|c| c.is_ascii_lowercase()) {
            continue;
        }
        // `crate-manifest`, `--since`, `a-z`: an id, a flag or a range, not a symbol.
        let w = w.trim_end_matches('-');
        if w.starts_with('-') && w.trim_start_matches('-').starts_with(|c: char| c.is_alphabetic()) {
            continue;
        }
        let w = w.trim_start_matches('-');
        if w.contains('-') {
            continue;
        }
        let parts: Vec<&str> = w.split('.').filter(|p| !p.is_empty()).collect();
        let Some(&name) = parts.last() else { continue };
        let ident = name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !ident || name.len() < 3 || SKIP.contains(&name) {
            continue;
        }
        let container = (parts.len() >= 2)
            .then(|| parts[parts.len() - 2].to_string())
            .filter(|c| c.chars().next().is_some_and(|x| x.is_uppercase()));
        if !out.iter().any(|(c, n)| n == name && *c == container) {
            out.push((container, name.to_string()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_names_from_a_search_pattern() {
        let n = |p: &str| {
            pattern_names(p).into_iter().map(|(c, n)| c.map(|c| format!("{c}.{n}")).unwrap_or(n)).collect::<Vec<_>>()
        };
        assert_eq!(n(r"def flush\("), vec!["flush"]);
        assert_eq!(n(r"Batcher\.flush"), vec!["Batcher.flush"]);
        assert_eq!(n(r"class\s+QuerySet\b"), vec!["QuerySet"]);
        assert_eq!(n("retry_policy|backoff"), vec!["retry_policy", "backoff"]);
        assert_eq!(n(r"\bfn\s+parse_file"), vec!["parse_file"]);
        assert!(n(r"^\s*#\s*TODO").is_empty());
        // A lowercase module before the dot isn't a class.
        assert_eq!(n("os.path.join"), vec!["join"]);
        // Kebab-case words, flags and ranges aren't symbols.
        assert_eq!(n("crate-manifest|id: clippy"), vec!["clippy"]);
        assert_eq!(n(r"--since|[a-z_]+_total"), vec!["_total"]);
        assert_eq!(n("a - b"), Vec::<String>::new());
        assert_eq!(n("definitions, e.g.|name the file to pick one"), Vec::<String>::new(), "a phrase is text");
        assert_eq!(n("the retry_policy setting is off"), vec!["retry_policy"]);
        assert_eq!(n(r"def flush\("), vec!["flush"]);
    }
}
