//! The `search` moment: when a search names code the index defines, where it is, what uses it
//! and the notes on it.

use std::path::Path;
use std::time::{Duration, Instant};

use super::notes::note_item;
use super::prompt::symbol_key;
use super::users::{Users, users_of};
use super::words::{Hints, code_shaped, common};
use super::{Hub, Item, Request, Touched, count, count_verb, generated, list, relative};
use crate::index::{CodeIndex, Lang, Symbol};
use crate::notes::Anchor;

/// A search the agent runs (X5): when its pattern names code the index defines, where that is,
/// what uses it and the notes on it, next to the matching lines. A pattern that names no
/// definition, a name with more than a few, or one used all over, adds nothing: the search
/// answers that best.
///
/// Only of the code it can find: a search of Python files isn't for a TypeScript type of the name.
pub(super) fn search(hub: &Hub, idx: &CodeIndex, root: &Path, req: &Request, hints: Hints, items: &mut Vec<Item>) {
    if hints == Hints::Off {
        return;
    }
    let names = pattern_names(req.pattern.as_deref().unwrap_or(""), hints);
    if names.is_empty() {
        return;
    }
    let notes = hub.context.notes(idx, root);
    let scope = Scope::of(root, req);
    let mut found = Vec::new();
    for (container, name) in names.into_iter().take(8) {
        let defs: Vec<Symbol> = idx
            .search(&name, 40)
            .into_iter()
            .filter(|s| s.name == name && (container.is_none() || s.container == container))
            .filter(|s| scope.holds(&s.path))
            .collect();
        // Generated code isn't in the index, and is often what a search of it is for.
        if let Some(s) = scope.generated(idx, &name).filter(|s| container.is_none() || s.container == container) {
            let from = generated::source(root, &s.path).map(|f| format!(", from `{f}`")).unwrap_or_default();
            items.push(Item {
                key: symbol_key(&[&s], &name),
                kind: "symbol",
                text: format!("`{}` {} at {}:{}, in generated code{from}", s.qualified(), s.kind, s.path, s.line),
                reason: format!("the search is for `{name}`; a change goes in what it's generated from"),
            });
        }
        let code: Vec<&Symbol> = defs.iter().filter(|s| !crate::impact::is_test_path(&s.path)).collect();
        let mut defs: Vec<Symbol> = if code.is_empty() { defs } else { code.into_iter().cloned().collect() };
        if defs.is_empty() || defs.len() > hints.max_definitions() || idx.files_using(&name).len() > hints.max_files() {
            continue;
        }
        defs.sort_by_key(|s| aside(&s.path));
        found.push((name, defs));
    }
    // A mock or a benchmark of the same name is rarely what the search is for.
    found.sort_by_key(|(_, defs)| aside(&defs[0].path));
    for (name, defs) in found.into_iter().take(2) {
        for s in defs.iter().filter_map(|s| in_checkout(root, s)).take(2) {
            let s = &s;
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
                key: symbol_key(&[s], &name),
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
    }
}

/// The files a search looks in.
struct Scope {
    /// Files it names, and folders (with a `/` at the end), in the repository.
    files: Vec<String>,
    folders: Vec<String>,
    /// The language families of the files it names or is limited to. Empty: any.
    families: Vec<u8>,
}

impl Scope {
    fn of(root: &Path, req: &Request) -> Scope {
        let mut s = Scope { files: vec![], folders: vec![], families: vec![] };
        let cwd = Path::new(req.cwd.as_deref().unwrap_or("."));
        for p in &req.paths {
            let abs = cwd.join(p);
            let Some(rel) = relative(root, &abs.to_string_lossy()) else { continue };
            if abs.is_file() { s.files.push(rel) } else { s.folders.push(format!("{}/", rel.trim_end_matches('/'))) }
        }
        let family = |p: &str| Lang::from_path(Path::new(p)).map(Lang::family);
        s.families.extend(s.files.iter().filter_map(|f| family(f)));
        for k in &req.kinds {
            // `*.py`, `src/**/*.{ts,tsx}`, or a type's name.
            let ends = k.rsplit_once('.').map_or(k.as_str(), |(_, e)| e);
            let ends =
                ends.trim_matches(|c| c == '{' || c == '}').split(',').map(|e| match e.trim_start_matches("*.") {
                    "python" => "py",
                    "rust" => "rs",
                    "ruby" => "rb",
                    "kotlin" => "kt",
                    "csharp" => "cs",
                    "typescript" => "ts",
                    "javascript" => "js",
                    e => e,
                });
            s.families.extend(ends.filter_map(|e| family(&format!("x.{e}"))));
        }
        s
    }

    /// Whether a definition there may be what the search is for.
    fn holds(&self, path: &str) -> bool {
        self.families.is_empty()
            || Lang::from_path(Path::new(path)).is_some_and(|l| self.families.contains(&l.family()))
    }

    /// A definition of the name in the generated files it looks in. Those are read from disk: only
    /// for as long as nobody notices.
    fn generated(&self, idx: &CodeIndex, name: &str) -> Option<Symbol> {
        let all = self.files.is_empty() && self.folders.is_empty();
        let within = |p: &str| {
            self.holds(p)
                && (all || self.files.iter().any(|f| f == p) || self.folders.iter().any(|d| p.starts_with(d.as_str())))
        };
        let until = Instant::now() + Duration::from_millis(80);
        idx.generated_defs_in(name, 1, |p| within(p) && Instant::now() < until).into_iter().next()
    }
}

/// A symbol of the project's index as the checkout has it: a worktree's lines may be others, and
/// it may not define it at all.
fn in_checkout(root: &Path, s: &Symbol) -> Option<Symbol> {
    let text = std::fs::read_to_string(root.join(&s.path)).ok()?;
    let line = text.lines().nth(s.line.checked_sub(1)?);
    if line.is_some_and(|l| {
        l.contains(&s.name) && s.sig.as_deref().is_none_or(|g| g.lines().next().is_some_and(|g| l.contains(g.trim())))
    }) {
        return Some(s.clone());
    }
    let parsed = crate::index::parse_source(Lang::from_path(Path::new(&s.path))?, &s.path, &text)?;
    parsed.syms.into_iter().find(|x| x.name == s.name && x.container == s.container)
}

/// Code beside the product's own: tests, mocks, fixtures, benchmarks and examples.
fn aside(path: &str) -> bool {
    const FOLDERS: &[&str] = &[
        "bench",
        "benches",
        "benchmark",
        "benchmarks",
        "mock",
        "mocks",
        "__mocks__",
        "fixtures",
        "testdata",
        "examples",
    ];
    let lower = path.to_ascii_lowercase();
    let (dir, file) = lower.rsplit_once('/').unwrap_or(("", &lower));
    let stem = file.split('.').next().unwrap_or(file);
    crate::impact::is_test_path(path)
        || dir.split('/').any(|d| FOLDERS.contains(&d))
        || file.contains(".mock.")
        || stem.split(['_', '-']).any(|w| matches!(w, "bench" | "benchmark" | "mock" | "mocks"))
}

/// The files that use the same name as another language writes it: a Python `cart_total` is
/// `cartTotal` to the app that asks for it over GraphQL or JSON. None when it has one spelling.
pub(super) fn other_spelling(idx: &CodeIndex, s: &Symbol) -> Option<(String, Vec<String>)> {
    let camel =
        Some(crate::contracts::camel(&s.name)).filter(|c| s.name.trim_matches('_').contains('_') && *c != s.name);
    let other = camel.or_else(|| crate::index::explore::snake_case(&s.name))?;
    let family = |p: &str| Lang::from_path(Path::new(p)).map(|l| l.family());
    let mut files: Vec<String> = idx
        .files_using(&other)
        .into_iter()
        .map(|(p, _)| p.to_string())
        .filter(|p| family(p) != family(&s.path))
        .collect();
    files.sort_by_key(|p| aside(p));
    Some((other, files))
}

/// What to say of a symbol no use was found for. That nothing uses it is said only when nothing
/// else names it: not when files that don't import it have the name, when another language would
/// write it differently (in a query's text, which isn't indexed as code), or when a decorator or
/// attribute hands it to a framework.
fn no_use(idx: &CodeIndex, s: &Symbol, spelled: bool) -> String {
    let named: Vec<String> =
        idx.files_using(&s.name).into_iter().map(|(p, _)| p.to_string()).filter(|p| *p != s.path).collect();
    if !named.is_empty() {
        return format!("; {} the name without importing it", count_verb(named.len(), "other file", "has", "have"));
    }
    if spelled || decorator(idx, s).is_some() { String::new() } else { "; no other file here names it".into() }
}

/// The decorator or attribute on a symbol, up to its arguments: `@app.get`, `#[tool`.
pub(super) fn decorator(idx: &CodeIndex, s: &crate::index::Symbol) -> Option<String> {
    let content = idx.file_content(&s.path)?;
    let above = content.lines().nth(s.line.checked_sub(2)?)?.trim_start();
    let at = content.lines().nth(s.line - 1)?.trim_start();
    let mark = |l: &&str| l.starts_with('@') || l.starts_with("#[") || l.starts_with('[');
    let line = [above, at].into_iter().find(mark)?;
    Some(line.split(['(', ']', ' ']).next().unwrap_or(line).to_string())
}

/// What uses a symbol, saying how each was found: files that import it (an import backs the
/// use), then files that use its name (matched by name, where imports don't settle it).
pub(super) fn used_by(idx: &CodeIndex, s: &Symbol) -> (String, Option<Users>) {
    let mut users = users_of(idx, &s.path, &Touched { name: s.name.clone(), container: s.container.clone() });
    if let Some(u) = &mut users {
        u.linked.sort_by_key(|p| aside(p));
        u.by_name.sort_by_key(|p| aside(p));
    }
    let other = other_spelling(idx, s);
    let mut text = match &users {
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
        // Several classes have a method of the name.
        Some(u) if u.unsettled => String::new(),
        _ => no_use(idx, s, other.is_some()),
    };
    if let Some((name, files)) = other.filter(|(_, f)| !f.is_empty()) {
        text.push_str(&format!("; as `{name}` in {}: {}", count(files.len(), "file"), list(&files, 3)));
    }
    (text, users)
}

/// The code names a search pattern holds, in order: `def flush\(` → flush, `Batcher\.flush` →
/// (Batcher, flush). A name counts when it is written like code (`retry_policy`, `QuerySet`,
/// `Batcher.flush`), follows a definition word (`def flush`), is called (`flush\(`), or is the
/// whole pattern and starts with a capital (`Batcher`); never when it is a common word. Plain
/// words in an alternation (`Fix|Bug`) or a phrase are text, not code.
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

    /// A field the web app asks for by its GraphQL name isn't "unused", and neither is one a
    /// framework is handed; the product's code comes before a mock and a benchmark.
    #[test]
    fn says_what_uses_a_name_only_when_it_knows() {
        let t = std::env::temp_dir().join(format!("gm-ctxsearch-{}", uuid::Uuid::new_v4().simple()));
        let w = |p: &str, s: &str| {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), s).unwrap();
        };
        w(
            "api/menu.py",
            "class Menu:\n    @field\n    def soup_of_day(self):\n        return 1\n\n    @field\n    def dessert(self):\n        return 2\n\n\ndef alone():\n    return 3\n\n\ndef day_price():\n    return 4\n",
        );
        w("web/menu.ts", "export function show(d: any) {\n  return d.soupOfDay;\n}\n");
        w("api/other.py", "def run():\n    alone_ish = 1\n    return alone_ish\n");
        w("bench/soup.py", "def soup_of_day():\n    return 0\n");
        let idx = CodeIndex::build(&t).unwrap();
        let uses = |name: &str, container: Option<&str>| {
            used_by(&idx, &idx.sym(idx.symbol_at("api/menu.py", name, container).unwrap()).to_symbol()).0
        };
        let soup = uses("soup_of_day", Some("Menu"));
        assert!(soup.ends_with("as `soupOfDay` in 1 file: `web/menu.ts`"), "{soup}");
        assert!(!soup.contains("no other file"), "{soup}");
        assert_eq!(uses("dessert", Some("Menu")), "", "a decorator hands it to something");
        assert_eq!(uses("day_price", None), "", "a query may ask for `dayPrice`");
        assert_eq!(uses("alone", None), "; no other file here names it");
        assert!(aside("bench/soup.py") && aside("web/menu.mock.ts") && aside("tools/bench_menu.py"));
        assert!(!aside("api/menu.py") && !aside("src/benchmarking_page.ts"));
        let _ = std::fs::remove_dir_all(&t);
    }

    /// Generated Python and a TypeScript type share a name: a search of Python files is for the first.
    #[test]
    fn a_search_gets_the_definitions_it_can_find() {
        let t = std::env::temp_dir().join(format!("gm-ctxscope-{}", uuid::Uuid::new_v4().simple()));
        for (p, s) in [
            ("gen/seed_pb2.py", "# Code generated by protoc. DO NOT EDIT.\nclass SeedPacket:\n    weight = 0\n"),
            ("proto/seed.proto", "message SeedPacket { int32 weight = 1; }\n"),
            ("web/src/seed.ts", "export interface SeedPacket { color: string }\n"),
            ("api/a.py", "x = 1\n"),
        ] {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), s).unwrap();
        }
        crate::git::run(&t, &["init", "-q", "-b", "main"]).unwrap();
        crate::git::run(&t, &["add", "-A"]).unwrap();
        let t = t.canonicalize().unwrap();
        let hub = Hub::new("t".into(), "tok".into(), None);
        let idx = CodeIndex::build(&t).unwrap();
        let ask = |paths: &[&str], kinds: &[&str]| {
            let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let req = Request {
                pattern: Some("class SeedPacket".into()),
                cwd: Some(t.to_string_lossy().into()),
                paths: list(paths),
                kinds: list(kinds),
                ..Default::default()
            };
            let mut items = vec![];
            search(&hub, &idx, &t, &req, Hints::Default, &mut items);
            items.into_iter().map(|i| i.text).collect::<Vec<_>>()
        };
        let py = "`SeedPacket` class at gen/seed_pb2.py:2, in generated code, from `proto/seed.proto`";
        assert_eq!(ask(&["gen/seed_pb2.py"], &[]), [py]);
        assert_eq!(ask(&[], &["py"]), [py]);
        assert_eq!(ask(&["gen"], &["*.py"]), [py]);
        assert!(ask(&["api/a.py"], &[]).is_empty() && ask(&["api"], &["*.{py,pyi}"]).is_empty());
        let ts = ask(&["web"], &["*.tsx"]);
        assert!(ts.len() == 1 && ts[0].starts_with("`SeedPacket` interface at web/src/seed.ts:1"), "{ts:?}");
        assert_eq!(ask(&[], &[]).len(), 2);
        std::fs::remove_dir_all(&t).unwrap();
    }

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
