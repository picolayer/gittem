//! The `search` moment: when a search names code the index defines, where it is, what uses it
//! and the notes on it.

use std::path::Path;

use super::files::{Users, users_of};
use super::notes::note_item;
use super::prompt::symbol_key;
use super::words::{Hints, code_shaped, common};
use super::{Hub, Item, Touched, count, count_verb, list};
use crate::index::CodeIndex;
use crate::notes::Anchor;

/// A search the agent runs (X5): when its pattern names code the index defines, where that is,
/// what uses it and the notes on it, next to the matching lines. A pattern that names no
/// definition, a name with more than a few, or one used all over, adds nothing: the search
/// answers that best.
pub(super) fn search(hub: &Hub, idx: &CodeIndex, root: &Path, pattern: &str, hints: Hints, items: &mut Vec<Item>) {
    if hints == Hints::Off {
        return;
    }
    let names = pattern_names(pattern, hints);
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
        if defs.is_empty() || defs.len() > hints.max_definitions() || idx.files_using(&name).len() > hints.max_files() {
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
            let (used, users) = used_by(idx, s);
            items.push(Item {
                key: symbol_key(&[*s], &name),
                kind: "symbol",
                text: format!("{at}{used}"),
                reason: format!(
                    "the search is for `{name}`; `find_references` lists each use{}",
                    if users.is_some_and(|u| u.method) { ", checked by a language server where one runs" } else { "" }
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
/// (Batcher, flush). A name counts when it is written like code (`retry_policy`, `QuerySet`,
/// `Batcher.flush`), follows a definition word (`def flush`), is called (`flush\(`), or is the
/// whole pattern and starts with a capital (`Batcher`); never when it is a common word. Plain
/// words in an alternation (`Fix|Bug`) or a phrase are text, not code.
/// What uses a symbol, saying how each was found: files that import it (an import backs the
/// use), then files that use its name (matched by name, where imports don't settle it).
pub(super) fn used_by(idx: &CodeIndex, s: &crate::index::Symbol) -> (String, Option<Users>) {
    let users = users_of(idx, &s.path, &Touched { name: s.name.clone(), container: s.container.clone() });
    let text = match &users {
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
        Some(u) if !u.by_name.is_empty() => {
            format!("; {} by name: {}", count_verb(u.by_name.len(), "file", "uses it", "use it"), list(&u.by_name, 5))
        }
        _ => "; no other file uses it".into(),
    };
    (text, users)
}

fn pattern_names(pattern: &str, hints: Hints) -> Vec<(Option<String>, String)> {
    const DEFINES: &[&str] = &[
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
        "const",
        "let",
        "var",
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
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '.' || c == '-';
    let mut words: Vec<(usize, &str)> = Vec::new();
    let mut start = None;
    for (i, c) in clean.char_indices() {
        match (is_word(c), start) {
            (true, None) => start = Some(i),
            (false, Some(a)) => {
                words.push((a, &clean[a..i]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(a) = start {
        words.push((a, &clean[a..]));
    }
    let alone = words.len() == 1 && !clean.contains('|');
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    let mut after_define = false;
    for (at, w) in words {
        let defined_here = std::mem::replace(&mut after_define, DEFINES.contains(&w));
        // `crate-manifest`, `--since`, `a-z`: an id, a flag or a range, not a symbol.
        let w = w.trim_end_matches('-');
        if w.starts_with('-') || w.contains('-') {
            continue;
        }
        let parts: Vec<&str> = w.split('.').filter(|p| !p.is_empty()).collect();
        let Some(&name) = parts.last() else { continue };
        let ident = name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !ident || name.len() < 3 || DEFINES.contains(&name) || common(name) {
            continue;
        }
        let called = clean[at + w.len()..].trim_start().starts_with('(');
        let qualified =
            parts.len() >= 2 && parts.iter().all(|p| p.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_'));
        let shaped = code_shaped(name) || qualified;
        let capital = alone && name.len() >= 4 && name.chars().next().is_some_and(char::is_uppercase);
        let wanted = match hints {
            Hints::Off => false,
            // Exact: the pattern is that one name, or its definition or call.
            Hints::Exact => (alone && (shaped || capital)) || defined_here || called,
            Hints::Default => shaped || defined_here || called || capital,
        };
        if !wanted {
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

    fn n(p: &str) -> Vec<String> {
        pattern_names(p, Hints::Default)
            .into_iter()
            .map(|(c, n)| c.map(|c| format!("{c}.{n}")).unwrap_or(n))
            .collect::<Vec<_>>()
    }

    #[test]
    fn reads_names_from_a_search_pattern() {
        assert_eq!(n(r"def flush\("), vec!["flush"]);
        assert_eq!(n(r"Batcher\.flush"), vec!["Batcher.flush"]);
        assert_eq!(n(r"class\s+QuerySet\b"), vec!["QuerySet"]);
        assert_eq!(n("Batcher"), vec!["Batcher"]);
        assert_eq!(n("retry_policy|backoff"), vec!["retry_policy"], "a plain word in an alternation is text");
        assert_eq!(n(r"\bfn\s+parse_file"), vec!["parse_file"]);
        assert_eq!(n(r"flush\("), vec!["flush"]);
        assert!(n(r"^\s*#\s*TODO").is_empty());
        // A lowercase module before the dot isn't a class.
        assert_eq!(n("os.path.join"), vec!["join"]);
        // Kebab-case words, flags and ranges aren't symbols.
        assert!(n("crate-manifest|id: clippy").is_empty());
        assert!(n(r"--since|[a-z_]+_total").is_empty());
        assert!(n("a - b").is_empty());
        assert!(n("definitions, e.g.|name the file to pick one").is_empty(), "a phrase is text");
        assert_eq!(n("the retry_policy setting is off"), vec!["retry_policy"]);
        assert_eq!(n("_outer_class_name"), vec!["_outer_class_name"]);
        assert_eq!(n("buildPalette"), vec!["buildPalette"]);
    }

    /// The searches a session ran on a large monorepo, rebuilt: English words in a regex, a
    /// commit-title regex, plain words, a path. None names code.
    #[test]
    fn common_words_in_a_search_are_not_code() {
        for p in [
            "indexer|code intelligence|impact|blast radius",
            r"\] (Fix|Bug|Hotfix|Improvement):",
            "^[0-9.]* *mobile/",
            "tests",
            "Tests",
            "action|order|invoice",
            "auth",
            "Fix",
            "GitHub",
            "App",
            "impact",
        ] {
            assert!(n(p).is_empty(), "{p}: {:?}", n(p));
        }
        // Exact: only a pattern that is the name, its definition or its call.
        let exact = |p: &str| pattern_names(p, Hints::Exact).into_iter().map(|(_, n)| n).collect::<Vec<_>>();
        assert_eq!(exact("_outer_class_name"), vec!["_outer_class_name"]);
        assert!(exact("the retry_policy setting").is_empty());
        assert_eq!(exact(r"def flush\("), vec!["flush"]);
        assert!(pattern_names("_outer_class_name", Hints::Off).is_empty());
    }
}
