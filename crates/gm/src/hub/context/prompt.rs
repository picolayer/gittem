//! The `prompt` moment: the files and symbols a prompt names, the notes on them, and the files
//! its words match.

use std::collections::HashSet;
use std::path::Path;

use super::notes::note_item;
use super::search::used_by;
use super::words::{Hints, code_shaped, common};
use super::{Item, NotesView, count_verb, list};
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

/// A name a text gives as code, and whether it was written as code on purpose: in backticks,
/// as a call (`name()`), or qualified (`Class.method`).
#[derive(Debug, PartialEq)]
struct Named {
    word: String,
    explicit: bool,
    /// Written as a call: only code is.
    called: bool,
}

/// Whether a word is a branch, here or on a remote, or a tag: "rebase on `staging`" means that,
/// whatever code shares the name.
fn is_ref(root: &Path, w: &str) -> bool {
    let plain = !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-');
    let refs = [format!("refs/heads/{w}"), format!("refs/remotes/*/{w}"), format!("refs/tags/{w}")];
    let args = ["for-each-ref", "--count=1", "--format=%(refname)", &refs[0], &refs[1], &refs[2]];
    plain && crate::git::read(root, &args).is_some_and(|o| !o.trim().is_empty())
}

/// Identifiers a text names as code: in backticks, `call()`, `Class.method`, and words written
/// like code (`CamelCase`, `snake_case`).
fn named_idents(text: &str) -> Vec<Named> {
    let mut out: Vec<Named> = Vec::new();
    let mut push = |w: &str, explicit: bool, call: bool| {
        let called = call || w.ends_with("()");
        let w = w.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_')).trim_end_matches("()");
        if w.len() < 3 {
            return;
        }
        match out.iter_mut().find(|x| x.word == w) {
            Some(x) => {
                x.explicit |= explicit;
                x.called |= called;
            }
            None => out.push(Named { word: w.to_string(), explicit, called }),
        }
    };
    let mut in_tick = false;
    for part in text.split('`') {
        if in_tick && part.len() <= 80 && !part.contains(' ') {
            push(part, true, false);
        }
        in_tick = !in_tick;
    }
    // `name()`: a call, whatever the name looks like.
    for (i, _) in text.match_indices("()") {
        let start = text[..i].rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).map_or(0, |j| j + 1);
        let w = text[start..i].trim_matches('.');
        if w.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
            push(w, true, true);
        }
    }
    for w in text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')) {
        let w = w.trim_matches('.');
        if w.contains('/') || w.len() < 4 {
            continue;
        }
        let dotted = w.contains('.')
            && w.split('.').all(|x| {
                x.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
                    && x.chars().all(|c| c.is_alphanumeric() || c == '_')
            })
            && !w.split('.').next_back().is_some_and(|e| e.len() <= 4 && e.chars().all(|c| c.is_ascii_lowercase()));
        if dotted {
            push(w, true, false);
        } else if !w.contains('.') && code_shaped(w) {
            push(w, false, false);
        }
    }
    out
}

/// Adds what the prompt's names point to, and returns the files it names.
pub(super) fn prompt(
    root: &Path,
    idx: &CodeIndex,
    notes: &NotesView,
    text: &str,
    hints: Hints,
    items: &mut Vec<Item>,
) -> Vec<String> {
    let words = text.split_whitespace().count();
    if text.trim().is_empty() || hints == Hints::Off {
        return vec![];
    }
    let mut on: Vec<String> = Vec::new();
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
        on.push(path.clone());
        let syms = idx.symbols_in(&path);
        let lines = idx.file_content(&path).map(|c| c.lines().count()).unwrap_or(0);
        let top: Vec<String> =
            syms.iter().filter(|s| s.container.is_none()).take(6).map(|s| s.name.to_string()).collect();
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
    // Symbols it names, written as code. In a long pasted text (a log, a transcript), or when
    // hints are exact, only names written as code on purpose count.
    let mut syms_n = 0;
    let mut named: Vec<(String, String)> = Vec::new(); // (file, qualified name)
    for Named { word: w, explicit, called } in named_idents(text) {
        if syms_n == 3 {
            break;
        }
        if !explicit && (words > 150 || hints == Hints::Exact) {
            continue;
        }
        let (container, name) = match w.rsplit_once('.') {
            Some((c, n)) => (Some(c.rsplit('.').next().unwrap_or(c).to_string()), n.to_string()),
            None => (None, w.clone()),
        };
        if common(&name) || common(&w) {
            continue;
        }
        let defs: Vec<crate::index::Symbol> = idx
            .search(&name, 40)
            .into_iter()
            .filter(|s| s.name == name && (container.is_none() || s.container == container))
            .collect();
        let defs: Vec<&crate::index::Symbol> = {
            let code: Vec<&crate::index::Symbol> =
                defs.iter().filter(|s| !crate::impact::is_test_path(&s.path)).collect();
            // Only tests define it: a helper there is rarely what a prompt means, unless it names the file.
            if code.is_empty() { defs.iter().filter(|s| on.contains(&s.path)).collect() } else { code }
        };
        // A name defined in many places, or used everywhere, says nothing about where to look.
        let used = idx.files_using(&name).len();
        if defs.is_empty() || defs.len() > hints.max_definitions() || used > hints.max_files() {
            continue;
        }
        if container.is_none() && !called && is_ref(root, &w) {
            continue;
        }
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
        // The file of a name defined once; one of several may not be the one meant.
        if let [s] = defs.as_slice()
            && !on.contains(&s.path)
        {
            on.push(s.path.clone());
        }
        for s in &defs {
            listed.insert(s.path.clone());
            named.push((s.path.clone(), s.qualified()));
        }
        // What uses it, counted as a search counts it; for a name defined in a few places, the
        // other files whose code names it.
        let uses = if let [s] = defs.as_slice() {
            used_by(idx, s).0
        } else {
            let elsewhere = idx.files_using(&name).iter().filter(|(p, _)| !defs.iter().any(|d| d.path == *p)).count();
            format!(
                "; {} the name (in code; comments, strings and docs aren't counted)",
                count_verb(elsewhere, "other file", "uses", "use")
            )
        };
        items.push(Item {
            key: symbol_key(&defs, &w),
            kind: "symbol",
            text: format!("{text}{uses}"),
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
    // A definition only counts as exact when its name would be a hint itself: rare and not a
    // common word. A long pasted text (a log, a transcript) gets no files, and nor does a prompt
    // whose best match `explore` isn't sure of.
    if (6..=150).contains(&words) && hints == Hints::Default {
        let r = idx.explore(text, &crate::index::ExploreOptions { limit: 6, budget: 0, tests: false });
        let specific = |w: &&str| match w.strip_prefix("defines ") {
            Some(d) => {
                let name = d.rsplit('.').next().unwrap_or(d);
                let defs = idx.defined_named(name);
                let code = |i: &usize| {
                    let path = idx.sym(*i).path;
                    !crate::impact::is_test_path(path) || on.iter().any(|x| x == path)
                };
                !common(name) && defs.len() <= hints.max_definitions() && defs.iter().any(code) && !is_ref(root, name)
            }
            None => !w.starts_with("words:"),
        };
        let exact: Vec<&str> = r
            .files
            .first()
            .map(|f| f.why.iter().map(String::as_str).filter(specific).take(2).collect())
            .unwrap_or_default();
        // An exact match that doesn't lead the rest is one among equals: explore itself isn't sure.
        let lines: Vec<String> = if exact.is_empty() || r.confidence.level != "high" {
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
                reason: format!("the best match is exact ({}) and leads the rest; the others rank by text and the dependency graph, not by a model, and may be off. The `explore` tool shows their code", exact.join(", ")),
            });
        }
    }
    on
}

/// The key of a hint about a symbol, the same from a prompt and from a search, so a session is
/// told about it once.
pub(super) fn symbol_key(defs: &[&crate::index::Symbol], w: &str) -> String {
    match defs {
        [one] => format!("sym:{}#{}", one.path, one.qualified()),
        _ => format!("name:{w}"),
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

    fn words(t: &str) -> Vec<String> {
        named_idents(t).into_iter().map(|n| n.word).collect()
    }

    #[test]
    fn reads_names_from_a_prompt() {
        let t = "Fix `Batcher.flush` in src/app/ingest/handler.py: it calls retry_policy twice (see File \"/srv/app/models/query.py\", line 12) and QuerySet.bulk_create breaks.";
        let p = named_paths(t);
        assert!(p.contains(&"src/app/ingest/handler.py".to_string()), "{p:?}");
        assert!(p.contains(&"/srv/app/models/query.py".to_string()), "{p:?}");
        let n = words(t);
        for w in ["Batcher.flush", "retry_policy", "QuerySet.bulk_create"] {
            assert!(n.contains(&w.to_string()), "{w} in {n:?}");
        }
        assert!(!n.iter().any(|w| w.ends_with(".py") || w == "Fix"), "{n:?}");
        // A call names code whatever it looks like; plain words don't, and neither do versions.
        assert_eq!(words("helper() and obj.save() break in 1.2.3; please clean up the code"), ["helper", "obj.save"]);
        // Written as code on purpose, or only shaped like it.
        let n = named_idents("see `flush` and buildPalette");
        assert_eq!(
            n,
            [
                Named { word: "flush".into(), explicit: true, called: false },
                Named { word: "buildPalette".into(), explicit: false, called: false }
            ]
        );
    }

    /// A common word in backticks (`name`), or a name defined in many places, isn't worth a
    /// line; a rare one is.
    #[test]
    fn a_prompt_skips_common_words_and_names_defined_in_many_places() {
        let t = std::env::temp_dir().join(format!("gm-ctxprompt-{}", uuid::Uuid::new_v4()));
        for i in 0..5 {
            let d = t.join(format!("pkg{i}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("m.py"), "def name():\n    return 1\n\n\ndef load_rows():\n    return 2\n").unwrap();
        }
        std::fs::write(t.join("only.py"), "def sha():\n    return 3\n\n\ndef impact():\n    return 4\n").unwrap();
        std::fs::write(t.join("uses_sha.py"), "from only import sha\n\n\ndef run():\n    return sha()\n").unwrap();
        // Mentions in docs, strings and comments aren't uses.
        std::fs::write(t.join("README.md"), "`sha` and `to_rows` are documented here.\n").unwrap();
        std::fs::write(t.join("one.py"), "def to_rows():\n    return 'to_rows'  # to_rows\n").unwrap();
        std::fs::write(t.join("two.py"), "def to_rows():\n    return 5\n").unwrap();
        std::fs::write(t.join("three.py"), "import one\n\n\ndef go():\n    return one.to_rows()\n").unwrap();
        let idx = CodeIndex::build(&t).unwrap();
        let ask = |p: &str, hints: Hints| {
            let mut items = Vec::new();
            prompt(&t, &idx, &NotesView::default(), p, hints, &mut items);
            items.into_iter().map(|i| i.text).collect::<Vec<_>>()
        };
        let texts = ask("Check the `name` field, the `sha`, `impact` and `load_rows`", Hints::Default);
        let symbols: Vec<&String> = texts.iter().filter(|x| x.starts_with('`')).collect();
        assert_eq!(symbols.len(), 1, "{texts:?}");
        assert!(symbols[0].starts_with("`sha` function at only.py"), "{texts:?}");
        // Each count says what it counts.
        assert!(symbols[0].ends_with("; used in 1 other file that imports it: `uses_sha.py`"), "{texts:?}");
        let two = ask("Where is `to_rows` defined?", Hints::Default);
        assert!(
            two.iter()
                .any(|x| x
                    .ends_with("; 1 other file uses the name (in code; comments, strings and docs aren't counted)")),
            "{two:?}"
        );
        assert!(ask("Check the `sha`", Hints::Off).is_empty());
        let named = |p: &str| prompt(&t, &idx, &NotesView::default(), p, Hints::Default, &mut Vec::new());
        assert_eq!(named("Change one.py, then `sha`, `to_rows` and `load_rows`"), ["one.py", "only.py"]);
        assert_eq!(ask("Check the `sha`", Hints::Exact).len(), 1);
        let _ = std::fs::remove_dir_all(&t);
    }

    /// A branch's name, and a helper only the tests have, aren't what a prompt asks about.
    #[test]
    fn a_branch_and_a_test_helper_are_not_code_to_look_at() {
        let t = std::env::temp_dir().join(format!("gm-ctxref-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(t.join("tests")).unwrap();
        std::fs::write(t.join("deploy.py"), "def staging():\n    return 1\n").unwrap();
        std::fs::write(t.join("tests/helpers.py"), "def seed_beds():\n    return 1\n").unwrap();
        for a in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-qm", "init"],
            &["branch", "staging"],
        ] {
            crate::git::run(&t, a).unwrap();
        }
        let idx = CodeIndex::build(&t).unwrap();
        let told = |p: &str| {
            let mut items = vec![];
            prompt(&t, &idx, &NotesView::default(), p, Hints::Default, &mut items);
            items.into_iter().map(|i| i.key).collect::<Vec<_>>()
        };
        assert_eq!(told("Rebase my branch on `staging` and push it"), [""; 0]);
        assert_eq!(told("Why does `staging()` return 1"), ["sym:deploy.py#staging"]);
        assert_eq!(told("Look at what `seed_beds` does for us here"), [""; 0]);
        assert!(
            told("Look at `seed_beds` in tests/helpers.py").contains(&"sym:tests/helpers.py#seed_beds".to_string())
        );
        std::fs::remove_dir_all(&t).unwrap();
    }
}
