//! Structural code search: ast-grep patterns such as `$A.unwrap()` or `useEffect($F, [])`, matched
//! against syntax trees rather than text. Runs over the code index's in-memory files: words in
//! the pattern pick the candidate files (from the index's identifier table, then a substring
//! check), and only those are parsed, on all cores.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

use ast_grep_core::matcher::PatternBuilder;
use ast_grep_core::tree_sitter::{LanguageExt, StrDoc, TSLanguage};
use ast_grep_core::{Language, Pattern, PatternError};
use serde::{Deserialize, Serialize};

use crate::index::{CodeIndex, Lang};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AgLang(pub Lang);

impl<'de> Deserialize<'de> for AgLang {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        Lang::from_name(&name)
            .map(AgLang)
            .ok_or_else(|| serde::de::Error::custom(format!("`{name}` isn't a language gittem reads")))
    }
}

/// Languages where `$X` isn't an identifier get the metavariable written with `µ` before parsing
/// (as ast-grep's own language packs do).
fn expando(l: Lang) -> char {
    match l {
        Lang::TypeScript | Lang::Tsx | Lang::JavaScript => '$',
        _ => 'µ',
    }
}

impl Language for AgLang {
    fn pre_process_pattern<'q>(&self, query: &'q str) -> Cow<'q, str> {
        let ex = expando(self.0);
        if ex == '$' {
            return Cow::Borrowed(query);
        }
        let mut out = String::with_capacity(query.len());
        let mut dollars = 0;
        for c in query.chars() {
            if c == '$' {
                dollars += 1;
                continue;
            }
            let meta = c.is_ascii_uppercase() || c == '_' || dollars == 3;
            out.extend(std::iter::repeat_n(if meta { ex } else { '$' }, dollars));
            dollars = 0;
            out.push(c);
        }
        out.extend(std::iter::repeat_n(if dollars == 3 { ex } else { '$' }, dollars));
        Cow::Owned(out)
    }
    fn expando_char(&self) -> char {
        expando(self.0)
    }
    fn kind_to_id(&self, kind: &str) -> u16 {
        self.get_ts_language().id_for_node_kind(kind, true)
    }
    fn field_to_id(&self, field: &str) -> Option<u16> {
        self.get_ts_language().field_id_for_name(field).map(|f| f.get())
    }
    fn build_pattern(&self, builder: &PatternBuilder) -> Result<Pattern, PatternError> {
        builder.build(|src| StrDoc::try_new(src, *self))
    }
}

impl LanguageExt for AgLang {
    fn get_ts_language(&self) -> TSLanguage {
        self.0.language()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AstMatch {
    pub path: String,
    pub line: usize,
    pub end_line: usize,
    /// The matched code: whole when short, else its first lines.
    pub text: String,
    /// What each metavariable matched (`$A` → `A`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vars: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AstResult {
    pub total: usize,
    pub files_matched: usize,
    /// Files parsed (the rest were ruled out by the words in the pattern).
    pub files_scanned: usize,
    /// Files containing the pattern's words, before the check for its literal pieces.
    #[serde(default)]
    pub files_considered: usize,
    pub languages: Vec<String>,
    pub matches: Vec<AstMatch>,
    /// Languages where the pattern isn't valid code, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_valid_in: Vec<String>,
    pub ms: u64,
}

pub struct Compiled {
    pats: Vec<(Lang, Pattern)>,
    /// Per language, the identifiers in the pattern (not keywords, not metavariables): a match
    /// is only in a file the index knows uses all of them.
    idents: Vec<(Lang, Vec<String>)>,
    words: Vec<String>,
    /// The pattern's literal pieces between metavariables, without whitespace: a match's text,
    /// without whitespace, contains each of them.
    pieces: Vec<String>,
    vars: Vec<String>,
    pub not_valid_in: Vec<String>,
}

/// The words a match of the pattern must contain: its identifiers and keywords outside
/// metavariables.
pub fn words(pattern: &str) -> Vec<String> {
    let plain = re_meta().replace_all(pattern, " ");
    let mut out: Vec<String> = Vec::new();
    for w in plain.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        if w.len() >= 2 && !w.starts_with(|c: char| c.is_ascii_digit()) && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    }
    out
}

/// Compile the pattern for each language (all of them when `langs` is empty: it is kept where
/// it parses).
pub fn compile(pattern: &str, langs: &[Lang]) -> Compiled {
    let explicit = !langs.is_empty();
    let langs: Vec<Lang> = if explicit { langs.to_vec() } else { Lang::ALL.to_vec() };
    let mut pats = Vec::new();
    let mut not_valid_in = Vec::new();
    for l in langs {
        match Pattern::try_new(pattern, AgLang(l)) {
            Ok(p) => pats.push((l, p)),
            Err(e) if explicit => not_valid_in.push(format!("{}: {e}", l.name())),
            Err(_) => {}
        }
    }
    // Words that any match must contain: identifiers and keywords outside metavariables.
    let re = regex::Regex::new(r"\$\$\$(?:[A-Z_][A-Z0-9_]*)?|\$[A-Z_][A-Z0-9_]*|[A-Za-z_][A-Za-z0-9_]*").unwrap();
    let mut words = Vec::new();
    let mut vars = Vec::new();
    for m in re.find_iter(pattern) {
        let w = m.as_str();
        if let Some(v) = w.strip_prefix('$') {
            let v = v.trim_start_matches('$');
            if !v.is_empty() && !v.starts_with('_') && !vars.contains(&v.to_string()) {
                vars.push(v.to_string());
            }
        } else if w.len() >= 2 && !words.contains(&w.to_string()) {
            words.push(w.to_string());
        }
    }
    let idents = pats
        .iter()
        .map(|(l, _)| {
            let src = AgLang(*l).pre_process_pattern(pattern).to_string();
            let mut out = Vec::new();
            let mut parser = tree_sitter::Parser::new();
            if parser.set_language(&l.language()).is_ok()
                && let Some(tree) = parser.parse(&src, None)
            {
                let mut stack = vec![tree.root_node()];
                while let Some(n) = stack.pop() {
                    if crate::index::is_ident(n.kind()) {
                        let t = &src[n.byte_range()];
                        if t.len() >= 2 && !t.starts_with(['$', 'µ']) && !out.iter().any(|o| o == t) {
                            out.push(t.to_string());
                        }
                    }
                    let mut c = n.walk();
                    stack.extend(n.children(&mut c));
                }
            }
            (*l, out)
        })
        .collect();
    let pieces = re_meta()
        .split(pattern)
        .map(|p| p.chars().filter(|c| !c.is_whitespace()).collect::<String>())
        .filter(|p| p.len() >= 3)
        .collect();
    Compiled { pats, idents, words, vars, not_valid_in, pieces }
}

impl Compiled {
    /// Not valid code in any of the languages asked for.
    pub fn is_empty(&self) -> bool {
        self.pats.is_empty()
    }
}

/// The first and last line of each match in one file, on this thread. The file is parsed only
/// when it has the pattern's words.
pub fn lines(c: &Compiled, lang: Lang, content: &str) -> Vec<(usize, usize)> {
    let Some((_, pat)) = c.pats.iter().find(|(l, _)| *l == lang) else { return vec![] };
    if !c.words.iter().all(|w| content.contains(w.as_str())) || !has_pieces(content, &c.pieces) {
        return vec![];
    }
    let Ok(root) = ast_grep_core::AstGrep::<StrDoc<AgLang>>::try_new(content, AgLang(lang)) else { return vec![] };
    root.root().find_all(pat).map(|m| (m.start_pos().line() + 1, m.end_pos().line() + 1)).collect()
}

fn re_meta() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"\$\$\$(?:[A-Z_][A-Z0-9_]*)?|\$[A-Z_][A-Z0-9_]*").unwrap())
}

fn has_pieces(content: &str, pieces: &[String]) -> bool {
    if pieces.is_empty() {
        return true;
    }
    let squeezed: String = content.chars().filter(|c| !c.is_whitespace()).collect();
    pieces.iter().all(|p| squeezed.contains(p.as_str()))
}

/// Search files given as (path, language, content).
/// Matches sorted by file and line; `limit` of them, after skipping the first `offset`.
/// `text` gives the text of a file by its position in `files`.
pub fn search_files<T: std::ops::Deref<Target = str>>(
    c: &Compiled,
    files: &[(&str, Lang)],
    text: impl Fn(usize) -> T + Sync,
    offset: usize,
    limit: usize,
) -> AstResult {
    let keep = offset.saturating_add(limit);
    let start = Instant::now();
    let source = &text;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    // The files that could match, before any is parsed: those with every word of the pattern, then
    // those with its pieces.
    let of_lang: Vec<usize> = (0..files.len()).filter(|&i| c.pats.iter().any(|(l, _)| *l == files[i].1)).collect();
    let sifted: Vec<(usize, Vec<usize>)> = std::thread::scope(|s| {
        let sift = |part: &[usize]| {
            let (mut considered, mut cand) = (0, Vec::new());
            for &i in part {
                let content = source(i);
                if c.words.iter().all(|w| content.contains(w.as_str())) {
                    considered += 1;
                    if has_pieces(&content, &c.pieces) {
                        cand.push(i);
                    }
                }
            }
            (considered, cand)
        };
        let parts = of_lang.chunks(of_lang.len().div_ceil(threads).max(64));
        let hs: Vec<_> = parts.map(|part| s.spawn(move || sift(part))).collect();
        hs.into_iter().map(|h| h.join().expect("sifting files doesn't panic")).collect()
    });
    let considered = sifted.iter().map(|x| x.0).sum();
    let mut cand: Vec<usize> = sifted.into_iter().flat_map(|x| x.1).collect();
    // Files in path order, split into runs: each thread's first `keep` matches are then the
    // first of its run, so the first `keep` of all of them are the first in the repository, and
    // a page with an offset neither skips nor repeats a match.
    cand.sort_unstable_by(|&a, &b| files[a].0.cmp(files[b].0));
    let chunk = cand.len().div_ceil(threads.min(cand.len().max(1))).max(1);
    let mut per: Vec<(usize, usize, Vec<AstMatch>)> = std::thread::scope(|s| {
        let hs: Vec<_> = cand
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    let mut total = 0;
                    let mut hit = 0;
                    let mut out = Vec::new();
                    for &i in part {
                        let (path, lang) = &files[i];
                        let content = &*source(i);
                        let before = total;
                        for (pl, pat) in &c.pats {
                            if pl != lang {
                                continue;
                            }
                            let Ok(root) = ast_grep_core::AstGrep::<StrDoc<AgLang>>::try_new(content, AgLang(*lang))
                            else {
                                continue;
                            };
                            for m in root.root().find_all(pat) {
                                total += 1;
                                if out.len() >= keep {
                                    continue;
                                }
                                let text = m.text();
                                let (line, end_line) = (m.start_pos().line() + 1, m.end_pos().line() + 1);
                                let mut vars = BTreeMap::new();
                                for v in &c.vars {
                                    let env = m.get_env();
                                    if let Some(n) = env.get_match(v) {
                                        vars.insert(v.clone(), short(&n.text(), 120));
                                    } else {
                                        let multi = env.get_multiple_matches(v);
                                        if !multi.is_empty() {
                                            let s: Vec<String> = multi
                                                .iter()
                                                .map(|n| n.text().to_string())
                                                .filter(|t| t != ",")
                                                .collect();
                                            vars.insert(v.clone(), short(&s.join(", "), 120));
                                        }
                                    }
                                }
                                out.push(AstMatch {
                                    path: path.to_string(),
                                    line,
                                    end_line,
                                    text: excerpt(&text),
                                    vars,
                                });
                            }
                        }
                        if total > before {
                            hit += 1;
                        }
                    }
                    (total, hit, out)
                })
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let total = per.iter().map(|p| p.0).sum();
    let files_matched = per.iter().map(|p| p.1).sum();
    let mut matches: Vec<AstMatch> = per.iter_mut().flat_map(|p| std::mem::take(&mut p.2)).collect();
    matches.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    matches.truncate(keep);
    let matches: Vec<AstMatch> = matches.into_iter().skip(offset).collect();
    AstResult {
        total,
        files_matched,
        files_scanned: cand.len(),
        files_considered: considered,
        languages: c.pats.iter().map(|(l, _)| l.name().to_string()).collect(),
        matches,
        not_valid_in: c.not_valid_in.clone(),
        ms: start.elapsed().as_millis() as u64,
    }
}

/// Search the index's files, optionally only under `dir`.
pub fn search(idx: &CodeIndex, c: &Compiled, dir: &str, tests: bool, offset: usize, limit: usize) -> AstResult {
    let start = Instant::now();
    let dir = dir.trim_matches('/');
    // The pattern's identifiers narrow the files through the index before any content is read.
    let allowed: Vec<(Lang, Option<HashSet<u32>>)> = c
        .idents
        .iter()
        .map(|(l, ids)| {
            let mut set: Option<HashSet<u32>> = None;
            for w in ids {
                let fs = idx.files_with_name(w).unwrap_or_default();
                set = Some(match set {
                    None => fs,
                    Some(a) => a.intersection(&fs).copied().collect(),
                });
            }
            (*l, set)
        })
        .collect();
    let picked: Vec<usize> = idx
        .files
        .iter()
        .enumerate()
        .filter(|(i, f)| {
            allowed.iter().any(|(l, set)| *l == f.lang && set.as_ref().is_none_or(|a| a.contains(&(*i as u32))))
        })
        .filter(|(_, f)| {
            dir.is_empty() || f.path.starts_with(dir) && f.path[dir.len()..].starts_with('/') || f.path == dir
        })
        .filter(|(_, f)| tests || !crate::index::is_test_path(&f.path))
        .map(|(i, _)| i)
        .collect();
    let files: Vec<(&str, Lang)> = picked.iter().map(|&i| (idx.files[i].path.as_str(), idx.files[i].lang)).collect();
    let mut r = search_files(c, &files, |k| idx.files[picked[k]].text(), offset, limit);
    r.ms = start.elapsed().as_millis() as u64;
    r
}

fn short(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.len() <= n {
        return one;
    }
    let mut cut = n - 1;
    while !one.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &one[..cut])
}

fn excerpt(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let s = if lines.len() <= 4 {
        text.to_string()
    } else {
        format!("{}\n… ({} lines)", lines[..3].join("\n"), lines.len())
    };
    if s.len() > 600 { short(&s, 600) } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(c: &Compiled, files: &[(&str, Lang, &str)], offset: usize, limit: usize) -> AstResult {
        let names: Vec<(&str, Lang)> = files.iter().map(|f| (f.0, f.1)).collect();
        search_files(c, &names, |i| files[i].2, offset, limit)
    }

    #[test]
    fn finds_structural_matches_and_captures() {
        let ts = "function a() { useEffect(() => { go() }, []); useEffect(() => {}, [x]); }\n";
        let py = "import datetime\nx = datetime.now()\ny = datetime.now(tz=utc)\n";
        let rs = "fn f() { let a = g().unwrap(); let b = h()?; }\n";
        let files = [("a.ts", Lang::TypeScript, ts), ("b.py", Lang::Python, py), ("c.rs", Lang::Rust, rs)];

        let r = search(&compile("useEffect($F, [])", &[Lang::TypeScript]), &files, 0, 10);
        assert_eq!(r.total, 1, "{:?}", r.matches);
        assert!(r.matches[0].vars["F"].starts_with("() =>"));

        let r = search(&compile("datetime.now()", &[Lang::Python]), &files, 0, 10);
        assert_eq!(r.total, 1, "only the call without arguments");

        let r = search(&compile("datetime.now($$$)", &[Lang::Python]), &files, 0, 10);
        assert_eq!(r.total, 2, "bare $$$ matches any arguments");

        let r = search(&compile("$X.unwrap()", &[Lang::Rust]), &files, 0, 10);
        assert_eq!(r.total, 1);

        // Pages: the same order, the next ones after `offset`, the total unchanged.
        let many = "fn f() { a.unwrap(); b.unwrap(); c.unwrap(); d.unwrap(); e.unwrap(); }\n";
        let files = [("m.rs", Lang::Rust, many)];
        let all = search(&compile("$X.unwrap()", &[Lang::Rust]), &files, 0, 10);
        let page = search(&compile("$X.unwrap()", &[Lang::Rust]), &files, 2, 2);
        assert_eq!((page.total, page.matches.len()), (5, 2));
        assert_eq!(page.matches[0].vars["X"], all.matches[2].vars["X"]);
        assert_eq!(page.matches[1].vars["X"], "d");
        let past = search(&compile("$X.unwrap()", &[Lang::Rust]), &files, 9, 2);
        assert_eq!((past.total, past.matches.len()), (5, 0));

        // Pages are in file and line order whatever order the files come in, so they neither
        // skip nor repeat a match.
        let names: Vec<String> = (0..40).rev().map(|i| format!("f{i:02}.rs")).collect();
        let files: Vec<(&str, Lang, &str)> = names.iter().map(|n| (n.as_str(), Lang::Rust, many)).collect();
        let c = compile("$X.unwrap()", &[Lang::Rust]);
        let all: Vec<(String, String)> =
            search(&c, &files, 0, 1000).matches.into_iter().map(|m| (m.path, m.vars["X"].clone())).collect();
        assert_eq!(all.len(), 200);
        assert_eq!(all[0], ("f00.rs".to_string(), "a".to_string()));
        let mut paged = Vec::new();
        for off in (0..200).step_by(7) {
            paged.extend(search(&c, &files, off, 7).matches.into_iter().map(|m| (m.path, m.vars["X"].clone())));
        }
        assert_eq!(paged, all);
        assert_eq!(r.matches[0].vars["X"], "g()");
    }
}
