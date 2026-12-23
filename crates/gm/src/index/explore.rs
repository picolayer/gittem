//! Find the code for a question or an issue: ranked full-text search over the code index.
//!
//! The question is prose mixed with names, paths, modules and tracebacks. Each file gets:
//! - a BM25F score over four fields: its path, the names it defines, its declarations and doc
//!   lines, and its whole text. A long file is scored by its best part: as a whole, it holds
//!   most words of any question by chance;
//! - the score of its best-matching symbol, so one function that matches several words counts
//!   for more than the same words spread over a long file;
//! - boosts for what the question names exactly: a file path, a dotted module, `Class.method`,
//!   an identifier the file defines, an HTTP route it serves, a deployable whose code it is;
//! - a short random walk over the dependency graph from the best files, which lifts the code
//!   they use and are used by. A file much of the code uses gains as little from each step as
//!   it gives.
//!
//! When the first file stands out, the files of apps that neither use its app nor are used by
//! it move down. Test files come after code unless the question is about tests (about how they
//! run: then conftest files and test helpers rank like code), and so do demos, examples and
//! benchmarks unless it's about them. Each result says why it is there, and the answer says how
//! clearly the first file is the one. No model is involved: the same tree and question give the
//! same answer.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;

use super::{CodeIndex, Parsed, Symbol, is_test_path};

mod apps;
mod named;
mod question;
mod words;

use apps::Apps;

use question::read_question;
use words::{each_term, fnv};

/// Fields of a file: its path, the names it defines, declarations and doc lines, its text.
const FIELDS: usize = 4;
const WEIGHT: [f32; FIELDS] = [2.0, 3.0, 1.0, 1.0];
const B: [f32; FIELDS] = [0.3, 0.5, 0.5, 0.75];
const K1: f32 = 1.2;

/// A file longer than this is scored by its best part: as a whole, a file of tens of thousands
/// of lines holds most words of any question by chance.
const LONG_LINES: u32 = 1500;
/// Lines in a part of a long file. Parts overlap by half, so a function is whole in one of them.
const PART_LINES: usize = 200;
/// Long files among this many best text matches are scored by their parts.
const LONG_CANDIDATES: usize = 400;

/// Search terms of a file or of a part of one: (term, count per field), sorted by term, and each
/// field's length.
pub(crate) struct Terms {
    terms: Vec<(u32, [u8; FIELDS])>,
    len: [u32; FIELDS],
}

impl Terms {
    fn get(&self, t: u32) -> Option<&[u8; FIELDS]> {
        self.terms.binary_search_by_key(&t, |x| x.0).ok().map(|i| &self.terms[i].1)
    }

    fn collect(m: HashMap<u32, [u8; FIELDS]>, len: [u32; FIELDS]) -> Terms {
        let mut terms: Vec<(u32, [u8; FIELDS])> = m.into_iter().collect();
        terms.sort_unstable_by_key(|x| x.0);
        terms.shrink_to_fit();
        Terms { terms, len }
    }

    /// BM25F of these terms for the question's weighted terms.
    fn score(&self, q: &[(u32, f32)], avg: &[f32; FIELDS]) -> f32 {
        let norm: [f32; FIELDS] = std::array::from_fn(|f| 1.0 - B[f] + B[f] * self.len[f] as f32 / avg[f]);
        let mut s = 0.0;
        for &(t, w) in q {
            if let Some(tf) = self.get(t) {
                let x: f32 = (0..FIELDS).map(|f| WEIGHT[f] * tf[f] as f32 / norm[f]).sum();
                s += w * bm25(x, K1);
            }
        }
        s
    }
}

/// One file's search terms, and for a long file the terms of its parts, made when it is first a
/// good match.
pub(crate) struct FileTerms {
    all: Terms,
    lines: u32,
    parts: OnceLock<Vec<Terms>>,
}

impl FileTerms {
    fn get(&self, t: u32) -> Option<&[u8; FIELDS]> {
        self.all.get(t)
    }
}

/// Document frequencies and average field lengths over the files of one index snapshot.
pub(crate) struct TextIndex {
    df: HashMap<u32, u32>,
    avg: [f32; FIELDS],
    n: usize,
    /// file → (neighbour file, weight), both directions of the dependency edges.
    adj: Vec<Vec<(u32, f32)>>,
    /// Each file's total edge weight.
    degree: Vec<f32>,
    /// Apps and packages, made the first time a question has a clear best match, with the
    /// `explore.apps` setting they were made for.
    apps: std::sync::Mutex<Option<(Vec<String>, std::sync::Arc<Apps>)>>,
    /// Deployable units, found the first time a question names one by its kind.
    units: OnceLock<Vec<crate::topology::Unit>>,
}

/// The terms of a file, or of its lines `lines` (1-based, inclusive) and the symbols that start
/// there.
fn terms_of(p: &Parsed, text: &str, lines: Option<(usize, usize)>) -> Terms {
    let mut m: HashMap<u32, [u8; FIELDS]> = HashMap::new();
    let mut len = [0u32; FIELDS];
    let mut add = |field: usize, t: &str| {
        let e = m.entry(fnv(t)).or_default();
        e[field] = e[field].saturating_add(1);
        len[field] += 1;
    };
    let stem_path = p.path.rsplit_once('.').map(|(a, _)| a).unwrap_or(&p.path);
    each_term(stem_path, |t, _| add(0, t));
    // Module data (constants, variables) is found by name, but ranks as the file's content: in
    // scripts and config files its names match a question's words by chance.
    for s in p
        .syms
        .iter()
        .filter(|s| !matches!(s.kind.as_str(), "const" | "variable"))
        .filter(|s| lines.is_none_or(|(a, b)| (a..=b).contains(&s.line)))
    {
        each_term(&s.name, |t, _| add(1, t));
        if let Some(sig) = &s.sig {
            each_term(sig, |t, _| add(2, t));
        }
        if let Some(doc) = &s.doc {
            each_term(doc, |t, _| add(2, t));
        }
    }
    each_term(text, |t, _| add(3, t));
    Terms::collect(m, len)
}

fn file_terms(p: &Parsed) -> FileTerms {
    let lines = p.content.bytes().filter(|&b| b == b'\n').count() as u32 + 1;
    FileTerms { all: terms_of(p, &p.content, None), lines, parts: OnceLock::new() }
}

/// Overlapping parts of `PART_LINES` lines of a long file.
fn part_terms(p: &Parsed) -> Vec<Terms> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(p.content.match_indices('\n').map(|(i, _)| i + 1))
        .filter(|&i| i < p.content.len())
        .collect();
    let mut out = Vec::new();
    let mut first = 0;
    while first < starts.len() {
        let last = (first + PART_LINES).min(starts.len());
        let end = starts.get(last).copied().unwrap_or(p.content.len());
        out.push(terms_of(p, &p.content[starts[first]..end], Some((first + 1, last))));
        if last == starts.len() {
            break;
        }
        first += PART_LINES / 2;
    }
    out
}

impl TextIndex {
    fn build(idx: &CodeIndex) -> TextIndex {
        let next = AtomicUsize::new(0);
        let parsed = &idx.parsed;
        let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(parsed.len().max(1));
        std::thread::scope(|sc| {
            for _ in 0..workers {
                sc.spawn(|| {
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        let Some(p) = parsed.get(k) else { break };
                        p.terms.get_or_init(|| file_terms(p));
                    }
                });
            }
        });
        let mut df: HashMap<u32, u32> = HashMap::new();
        let mut total = [0f64; FIELDS];
        for p in parsed {
            let ft = p.terms.get_or_init(|| file_terms(p));
            for &(t, _) in &ft.all.terms {
                *df.entry(t).or_default() += 1;
            }
            for (f, l) in ft.all.len.iter().enumerate() {
                total[f] += *l as f64;
            }
        }
        let n = parsed.len().max(1);
        let avg = std::array::from_fn(|f| ((total[f] / n as f64) as f32).max(1.0));
        let mut adj: Vec<Vec<(u32, f32)>> = vec![Vec::new(); parsed.len()];
        let mut sorted: Vec<_> = idx.edges.iter().collect();
        sorted.sort();
        for (&(from, to), &w) in sorted {
            let w = (1.0 + w as f32).ln();
            adj[from].push((to as u32, w));
            adj[to].push((from as u32, w));
        }
        let degree = adj.iter().map(|a| a.iter().map(|x| x.1).sum::<f32>()).collect();
        TextIndex { df, avg, n, adj, degree, apps: Default::default(), units: OnceLock::new() }
    }

    fn apps(&self, idx: &CodeIndex, configured: &[String]) -> std::sync::Arc<Apps> {
        let mut g = self.apps.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((c, a)) = g.as_ref()
            && c == configured
        {
            return a.clone();
        }
        let a = std::sync::Arc::new(Apps::build(idx, configured));
        *g = Some((configured.to_vec(), a.clone()));
        a
    }

    fn idf(&self, t: u32) -> f32 {
        let df = self.df.get(&t).copied().unwrap_or(0) as f32;
        let n = self.n as f32;
        (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SymbolHit {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub line: usize,
    pub end_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileHit {
    pub path: String,
    pub score: f32,
    /// Why the file is here: the words it matched and what the question named.
    pub why: Vec<String>,
    /// Its symbols that match best, best first.
    pub symbols: Vec<SymbolHit>,
}

/// How clearly the first file is the answer.
#[derive(Debug, Clone, Serialize)]
pub struct Confidence {
    /// `high`: the first file defines or is a name the question gives, and leads the rest;
    /// `low`: nothing stands out, so the list is a guess; `medium` otherwise.
    pub level: &'static str,
    /// Why, and for `low`, what to try instead.
    pub why: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Explored {
    /// The search terms that weighed most, best first.
    pub terms: Vec<String>,
    pub files: Vec<FileHit>,
    pub confidence: Confidence,
    /// The code of the best symbols, verbatim, within the budget.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub code: String,
    /// Files the question named that aren't in the index.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_found: Vec<String>,
}

/// `explore:` in .gittem/project.yaml, for repositories whose layout gittem can't tell.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Folders that are apps or packages of their own, as globs (`apps/*`, `services/billing`).
    /// Default: the folders of package manifests.
    pub apps: Vec<String>,
    /// Test files that are infrastructure rather than tests, as globs (`tests/support/**`),
    /// besides conftest files and the files in test folders that aren't test cases.
    pub test_infrastructure: Vec<String>,
}

impl Settings {
    pub fn read(root: &std::path::Path) -> Settings {
        #[derive(serde::Deserialize, Default)]
        struct ProjectFile {
            #[serde(default)]
            explore: Option<Settings>,
        }
        let y = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
        serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.explore).unwrap_or_default()
    }

    fn infrastructure(&self) -> globset::GlobSet {
        let mut b = globset::GlobSetBuilder::new();
        for g in &self.test_infrastructure {
            if let Ok(g) = globset::Glob::new(g) {
                b.add(g);
            }
        }
        b.build().unwrap_or_else(|_| globset::GlobSet::empty())
    }
}

pub struct Options {
    pub limit: usize,
    /// Characters of code to return; 0 for none.
    pub budget: usize,
    /// Rank test files like code (default: after it).
    pub tests: bool,
}

fn bm25(tf: f32, k1: f32) -> f32 {
    tf / (k1 + tf)
}

impl CodeIndex {
    pub(super) fn text_index(&self) -> &TextIndex {
        self.text.get_or_init(|| TextIndex::build(self))
    }

    /// The code that answers a question or an issue, best first. See the module docs.
    pub fn explore(&self, question: &str, opt: &Options) -> Explored {
        let ti = self.text_index();
        let mut q = read_question(question);
        // A word the code never uses, written as one where the code writes two (`timezone`,
        // `localTime(at, zone)`): search for the two. Words the code uses are left as they are.
        let split: Vec<question::QTerm> = q
            .terms
            .iter()
            .filter(|t| !ti.df.contains_key(&t.id))
            .filter_map(|t| words::split_compound(&t.text, |id| ti.df.contains_key(&id)).map(|ab| (t.weight, ab)))
            .flat_map(|(w, (a, b))| [a, b].map(|x| question::QTerm { id: fnv(&x), text: x, weight: w * 0.7 }))
            .filter(|n| !q.terms.iter().any(|t| t.id == n.id))
            .collect();
        q.terms.extend(split);
        let qterms: Vec<(u32, f32)> =
            q.terms.iter().map(|t| (t.id, t.weight * ti.idf(t.id))).filter(|x| x.1 > 0.0).collect();
        let mut top_terms: Vec<(f32, &str)> = q
            .terms
            .iter()
            .filter(|t| ti.df.contains_key(&t.id))
            .map(|t| (t.weight * ti.idf(t.id), t.text.as_str()))
            .collect();
        top_terms.sort_by(|a, b| b.0.total_cmp(&a.0));

        // 1. BM25F over every file; a long file that matches well, by its best part.
        let nf = self.parsed.len();
        let mut text = vec![0f32; nf];
        for (fi, p) in self.parsed.iter().enumerate() {
            let Some(ft) = p.terms.get() else { continue };
            text[fi] = ft.all.score(&qterms, &ti.avg);
        }
        let mut best_text: Vec<usize> = (0..nf).filter(|&f| text[f] > 0.0).collect();
        if best_text.len() > LONG_CANDIDATES {
            best_text.select_nth_unstable_by(LONG_CANDIDATES, |&a, &b| text[b].total_cmp(&text[a]));
            best_text.truncate(LONG_CANDIDATES);
        }
        // A long file's best part: its position, and its first and last line.
        let mut best_part: HashMap<usize, (usize, usize, usize)> = HashMap::new();
        let long: Vec<usize> = best_text
            .into_iter()
            .filter(|&f| self.parsed[f].terms.get().is_some_and(|ft| ft.lines > LONG_LINES))
            .collect();
        // Their parts are made once per index, on several threads: a file of tens of thousands
        // of lines has hundreds.
        let next = AtomicUsize::new(0);
        let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(long.len());
        std::thread::scope(|sc| {
            for _ in 0..workers {
                sc.spawn(|| {
                    while let Some(&f) = long.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let p = &self.parsed[f];
                        if let Some(ft) = p.terms.get() {
                            ft.parts.get_or_init(|| part_terms(p));
                        }
                    }
                });
            }
        });
        for f in long {
            let p = &self.parsed[f];
            let Some(ft) = p.terms.get() else { continue };
            let parts = ft.parts.get_or_init(|| part_terms(p));
            let (i, s) = parts
                .iter()
                .map(|t| t.score(&qterms, &ti.avg))
                .enumerate()
                .fold((0, 0.0), |best, x| if x.1 > best.1 { x } else { best });
            text[f] = s;
            let first = i * PART_LINES / 2 + 1;
            best_part.insert(f, (i, first, first + PART_LINES - 1));
        }
        let max_text = text.iter().copied().fold(0.0, f32::max).max(1e-6);

        // 2. What the question names exactly.
        let mut boost = vec![0f32; nf];
        let mut why: HashMap<usize, Vec<String>> = HashMap::new();
        let mut not_found = Vec::new();
        for p in &q.paths {
            let hits: Vec<usize> = self.files_ending_with(p);
            if hits.is_empty() {
                not_found.push(p.clone());
            }
            let strong = p.contains('/');
            if hits.len() <= 3 || strong {
                for &f in hits.iter().take(5) {
                    boost[f] += if strong { 0.8 } else { 0.5 };
                    why.entry(f).or_default().push(format!("named: {p}"));
                }
            }
        }
        for d in &q.dotted {
            // The longest prefix that is a module file; what follows may be a symbol in it.
            for k in (1..=d.len()).rev() {
                let module = d[..k].join("/");
                let hits: Vec<usize> = [
                    format!("{module}.py"),
                    format!("{module}/__init__.py"),
                    format!("{module}.rs"),
                    format!("{module}/mod.rs"),
                    format!("{module}.go"),
                    format!("{module}.ts"),
                    format!("{module}/index.ts"),
                    format!("{module}.js"),
                ]
                .iter()
                .flat_map(|c| self.files_ending_with(c))
                .collect();
                if hits.is_empty() || (k == 1 && hits.len() > 1) {
                    continue;
                }
                for &f in hits.iter().take(3) {
                    let rest = d.get(k);
                    let defines = rest.is_some_and(|r| self.parsed[f].syms.iter().any(|s| &s.name == r));
                    boost[f] += if defines {
                        0.6
                    } else if k >= 2 {
                        0.4
                    } else {
                        0.2
                    };
                    why.entry(f).or_default().push(format!("module {}", d.join(".")));
                }
                break;
            }
            // `Class.method`: the files defining that method in that class.
            if d.len() >= 2 {
                let (c, m) = (&d[d.len() - 2], &d[d.len() - 1]);
                let defs: Vec<usize> =
                    self.files_with_name(m).map(|s| s.into_iter().map(|x| x as usize).collect()).unwrap_or_default();
                let mut found: Vec<usize> = defs
                    .into_iter()
                    .filter(|&f| {
                        self.parsed.get(f).is_some_and(|p| {
                            p.syms.iter().any(|s| {
                                &s.name == m
                                    && s.container.as_deref().is_some_and(|x| x == c || x.ends_with(&format!(".{c}")))
                            })
                        })
                    })
                    .collect();
                found.sort_unstable();
                found.dedup();
                if !found.is_empty() && found.len() <= 4 {
                    for f in found {
                        boost[f] += 0.5;
                        why.entry(f).or_default().push(format!("defines {c}.{m}"));
                    }
                }
            }
        }
        // file → (first line, last line, weight, name) of the question's names it defines.
        let mut defined: HashMap<usize, Vec<(usize, usize, f32, String)>> = HashMap::new();
        for (k, name) in q.idents.iter().enumerate().take(40) {
            let mut name = name.clone();
            let mut defs: HashSet<usize> = self.defining_files(&name);
            // An API's `camelCase` field is often a `snake_case` function in the code that serves it.
            if defs.is_empty()
                && let Some(snake) = snake_case(&name)
            {
                defs = self.defining_files(&snake);
                name = snake;
            }
            if defs.is_empty() || defs.len() > 6 {
                continue;
            }
            // Earlier mentions are usually the subject; later ones context.
            let w = 0.35 / (defs.len() as f32).sqrt() * if k < 10 { 1.0 } else { 0.6 };
            for f in defs {
                let (line, end) =
                    self.parsed[f].syms.iter().find(|s| s.name == name).map_or((0, 0), |s| (s.line, s.end_line));
                defined.entry(f).or_default().push((line, end, w, name.clone()));
            }
        }
        // A long file defines some of any question's names by chance: like its text, it counts
        // for the names it defines in the part that matches best, or else close together.
        for (f, mut hits) in defined {
            let long = self.parsed[f].terms.get().is_some_and(|ft| ft.lines > LONG_LINES);
            if let Some(&(_, a, b)) = best_part.get(&f) {
                hits.retain(|h| h.0 <= b && h.1 >= a);
            } else if long && hits.len() > 1 {
                hits.sort_by_key(|h| h.0);
                let best = (0..hits.len())
                    .max_by(|&a, &b| {
                        let sum = |i: usize| -> f32 {
                            hits[i..].iter().take_while(|h| h.0 < hits[i].0 + PART_LINES).map(|h| h.2).sum()
                        };
                        sum(a).total_cmp(&sum(b))
                    })
                    .unwrap_or(0);
                let start = hits[best].0;
                hits.retain(|h| h.0 >= start && h.0 < start + PART_LINES);
            }
            for (_, _, w, name) in hits {
                boost[f] += w;
                let e = why.entry(f).or_default();
                if e.len() < 6 {
                    e.push(format!("defines {name}"));
                }
            }
        }

        // Deployables the question names by kind, and HTTP routes it gives.
        let mut named = named::routes(self, &q);
        let mut notes = Vec::new();
        if !q.mentions.is_empty() {
            let units = ti.units.get_or_init(|| crate::topology::units(&self.root, self));
            let norm: Vec<f32> = text.iter().map(|t| t / max_text).collect();
            let d = named::deployables(self, units, &q, &norm);
            named.extend(d.hits);
            notes = d.notes;
        }
        for h in named {
            boost[h.file] += h.weight;
            let e = why.entry(h.file).or_default();
            if !e.contains(&h.why) {
                e.insert(0, h.why);
            }
        }

        // 3. The best symbol in each candidate file.
        let mut score: Vec<f32> = (0..nf).map(|f| text[f] / max_text + boost[f]).collect();
        let mut cand: Vec<usize> = (0..nf).filter(|&f| score[f] > 0.0).collect();
        cand.sort_by(|&a, &b| score[b].total_cmp(&score[a]));
        cand.truncate(300);
        let qmap: HashMap<u32, f32> = qterms.iter().copied().collect();
        let mut best_syms: HashMap<usize, Vec<(f32, usize)>> = HashMap::new();
        let mut max_sym = 1e-6f32;
        for &f in &cand {
            let p = &self.parsed[f];
            // A long file's symbols count in full in its best part: among thousands, some name
            // fits any question.
            let part = best_part.get(&f);
            let mut syms: Vec<(f32, usize)> = p
                .syms
                .iter()
                .enumerate()
                .filter(|(_, s)| !matches!(s.kind.as_str(), "const" | "variable"))
                .map(|(i, s)| {
                    let inside = part.is_none_or(|&(_, a, b)| s.line <= b && s.end_line >= a);
                    (symbol_score(s, &qmap) * if inside { 1.0 } else { OUTSIDE_PART }, i)
                })
                .filter(|x| x.0 > 0.0)
                .collect();
            syms.sort_by(|a, b| b.0.total_cmp(&a.0));
            syms.truncate(5);
            if let Some(b) = syms.first() {
                max_sym = max_sym.max(b.0);
            }
            best_syms.insert(f, syms);
        }
        for &f in &cand {
            if let Some(b) = best_syms.get(&f).and_then(|v| v.first()) {
                score[f] += 0.5 * b.0 / max_sym;
            }
        }

        // 4. A random walk with restart from the best files over the dependency graph.
        cand.sort_by(|&a, &b| score[b].total_cmp(&score[a]));
        let seeds: Vec<usize> = cand.iter().copied().take(20).collect();
        let seed_total: f32 = seeds.iter().map(|&f| score[f]).sum::<f32>().max(1e-6);
        let mut seed = vec![0f32; nf];
        for &f in &seeds {
            seed[f] = score[f] / seed_total;
        }
        let mut r = seed.clone();
        const ALPHA: f32 = 0.3;
        // Each step is shared by the degrees of both ends: a file that half the code uses (a
        // schema, a models file) is next to every match, so it gains as little from each as it
        // gives to each.
        for _ in 0..8 {
            let mut next: Vec<f32> = seed.iter().map(|s| (1.0 - ALPHA) * s).collect();
            for (f, &rf) in r.iter().enumerate() {
                if rf == 0.0 || ti.adj[f].is_empty() {
                    continue;
                }
                for &(g, w) in &ti.adj[f] {
                    next[g as usize] += ALPHA * rf * w / (ti.degree[f] * ti.degree[g as usize]).sqrt();
                }
            }
            r = next;
        }
        let max_r = r.iter().copied().fold(0.0, f32::max).max(1e-9);
        for (f, rf) in r.iter().enumerate() {
            if *rf > 0.0 && seed[f] == 0.0 {
                let add = 0.3 * rf / max_r;
                if add > 0.02 {
                    score[f] += add;
                    why.entry(f).or_default().push("uses or is used by a match".into());
                }
            } else {
                score[f] += 0.3 * rf / max_r;
            }
        }

        // 5. Tests after code, unless asked for; demos, examples and benchmarks too, unless the
        // question is about them. A question about how the tests run (their fixtures, database,
        // session) ranks their infrastructure like code: conftest files and test helpers.
        let settings = Settings::read(&self.root);
        let infrastructure = settings.infrastructure();
        let tests_asked = opt.tests;
        let asides_asked = q.terms.iter().any(|t| {
            ["demo", "example", "sample", "playground", "bench", "stories", "storybook"]
                .iter()
                .any(|w| t.text.starts_with(w))
        });
        let mut order: Vec<usize> = (0..nf).filter(|&f| score[f] > 0.0).collect();
        for &f in &order {
            let path = &self.parsed[f].path;
            let test = is_test_path(path)
                && !tests_asked
                && !(q.about_test_runs && (!is_test_case(path) || infrastructure.is_match(path)));
            if test || (!asides_asked && is_aside_path(path)) {
                score[f] *= 0.35;
            }
        }
        order.sort_by(|&a, &b| score[b].total_cmp(&score[a]).then(a.cmp(&b)));

        // 6. A clear best match keeps the list in its app: files of apps and packages that
        // neither use the first file's app nor are used by it move down.
        let exact = |f: usize| why.get(&f).is_some_and(|w| w.iter().any(|r| is_exact(r)));
        if order.len() > 1 && stands_out(score[order[0]], score[order[1]], exact(order[0])) {
            let apps = ti.apps(self, &settings.apps);
            let home = apps.of(order[0]);
            let mut moved = false;
            for &f in order.iter().skip(1).take(opt.limit.max(10) * 5) {
                if !apps.related(home, apps.of(f)) {
                    score[f] *= OTHER_APP;
                    moved = true;
                }
            }
            if moved {
                order.sort_by(|&a, &b| score[b].total_cmp(&score[a]).then(a.cmp(&b)));
            }
        }
        let exact_first = order.first().is_some_and(|&f| exact(f));
        order.truncate(opt.limit);

        let mut files = Vec::with_capacity(order.len());
        for &f in &order {
            let p = &self.parsed[f];
            let ft = p.terms.get();
            // A long file's words where it matched best.
            let part =
                best_part.get(&f).and_then(|&(i, _, _)| ft.and_then(|ft| ft.parts.get()).and_then(|ps| ps.get(i)));
            let mut matched: Vec<(f32, &str)> = q
                .terms
                .iter()
                .filter(|t| match part {
                    Some(part) => part.get(t.id).is_some(),
                    None => ft.is_some_and(|ft| ft.get(t.id).is_some()),
                })
                .map(|t| (t.weight * ti.idf(t.id), t.text.as_str()))
                .collect();
            matched.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut reasons: Vec<String> = why.remove(&f).unwrap_or_default();
            reasons.dedup();
            if !matched.is_empty() {
                reasons.push(format!("words: {}", matched.iter().take(6).map(|x| x.1).collect::<Vec<_>>().join(", ")));
            }
            let syms = match best_syms.get(&f) {
                Some(v) if !v.is_empty() => v.iter().map(|&(_, i)| hit(&p.syms[i])).collect(),
                _ => Vec::new(),
            };
            files.push(FileHit {
                path: p.path.clone(),
                score: (score[f] * 1000.0).round() / 1000.0,
                why: reasons,
                symbols: syms,
            });
        }
        let code = if opt.budget > 0 { self.code_for(&files, opt.budget) } else { String::new() };
        let mut confidence = confidence(&files, exact_first);
        if confidence.level != "high" && !notes.is_empty() {
            confidence.why = format!("{}. {}", confidence.why, notes.join("; "));
        }
        Explored {
            terms: top_terms.iter().take(12).map(|x| x.1.to_string()).collect(),
            files,
            confidence,
            code,
            not_found,
        }
    }

    /// Files whose path is `p` or ends with `/p`.
    fn files_ending_with(&self, p: &str) -> Vec<usize> {
        let p = p.trim_start_matches('/');
        if let Some(&f) = self.by_path.get(p) {
            return vec![f];
        }
        let suffix = format!("/{p}");
        // A path from another machine (a traceback): match its tail.
        let mut out: Vec<usize> =
            self.parsed.iter().enumerate().filter(|(_, x)| x.path.ends_with(&suffix)).map(|(i, _)| i).collect();
        if out.is_empty() && p.contains('/') {
            let segs: Vec<&str> = p.split('/').collect();
            for k in 1..segs.len().saturating_sub(1) {
                let tail = segs[k..].join("/");
                out = self
                    .parsed
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| x.path == tail || x.path.ends_with(&format!("/{tail}")))
                    .map(|(i, _)| i)
                    .collect();
                if !out.is_empty() {
                    break;
                }
            }
        }
        out
    }

    /// Files defining `name`, not counting plain module variables: in scripts and config files
    /// (`release = …` in a docs `conf.py`) they match a question's words by chance.
    fn defining_files(&self, name: &str) -> HashSet<usize> {
        let mut out = HashSet::new();
        if let Some(files) = self.files_with_name(name) {
            for f in files {
                if self
                    .parsed
                    .get(f as usize)
                    .is_some_and(|p| p.syms.iter().any(|s| s.name == name && s.kind != "variable"))
                {
                    out.insert(f as usize);
                }
            }
        }
        out
    }

    /// The best symbols' code, verbatim, in result order, until `budget` characters.
    fn code_for(&self, files: &[FileHit], budget: usize) -> String {
        let mut out = String::new();
        for f in files {
            let Some(&fi) = self.by_path.get(&f.path) else { continue };
            let p = &self.parsed[fi];
            let lines: Vec<&str> = p.content.lines().collect();
            for s in f.symbols.iter().take(2) {
                let end = s.end_line.min(s.line + 59).min(lines.len());
                if s.line == 0 || s.line > end {
                    continue;
                }
                let body = lines[s.line - 1..end].join("\n");
                let more =
                    if end < s.end_line { format!("\n… {} more lines", s.end_line - end) } else { String::new() };
                let piece = format!("── {}:{}-{} {}\n{body}{more}\n\n", f.path, s.line, s.end_line, s.name);
                if out.len() + piece.len() > budget {
                    return out;
                }
                out.push_str(&piece);
            }
        }
        out
    }
}

/// `cartTotal` → `cart_total`; None for a name that isn't camelCase.
pub(crate) fn snake_case(name: &str) -> Option<String> {
    let b = name.as_bytes();
    if name.contains('_') || !b.first().is_some_and(u8::is_ascii_lowercase) || !b.iter().any(u8::is_ascii_uppercase) {
        return None;
    }
    let mut out = String::with_capacity(name.len() + 4);
    for (i, &c) in b.iter().enumerate() {
        if c.is_ascii_uppercase() {
            let acronym_end = b[i - 1].is_ascii_uppercase() && b.get(i + 1).is_some_and(u8::is_ascii_lowercase);
            if !b[i - 1].is_ascii_uppercase() || acronym_end {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase() as char);
        } else {
            out.push(c as char);
        }
    }
    Some(out)
}

/// Files of other apps keep this much of their score when the first file stands out.
const OTHER_APP: f32 = 0.6;

/// A long file's symbols outside its best part count this much.
const OUTSIDE_PART: f32 = 0.7;

/// A reason that says the question names the file or what it defines.
fn is_exact(reason: &str) -> bool {
    ["named: ", "module ", "defines ", "deploys as ", "serves "].iter().any(|p| reason.starts_with(p))
}

/// Whether the first file is clearly the answer: it leads the second by a wide margin, or by a
/// fair one while matching a name the question gives.
fn stands_out(first: f32, second: f32, exact: bool) -> bool {
    let lead = (first - second) / first.max(1e-6);
    lead >= 0.3 || (exact && lead >= 0.15)
}

/// How clearly the first file is the answer, from its lead over the next ones and whether the
/// question names it or what it defines.
fn confidence(files: &[FileHit], exact: bool) -> Confidence {
    let s: Vec<f32> = files.iter().map(|f| f.score).collect();
    let Some(&first) = s.first() else {
        return Confidence { level: "low", why: "nothing matches the question's words".into() };
    };
    let lead = |k: usize| s.get(k).map_or(1.0, |x| (first - x) / first.max(1e-6));
    if stands_out(first, s.get(1).copied().unwrap_or(0.0), exact) && exact {
        return Confidence {
            level: "high",
            why: "the first file matches a name the question gives and leads the rest".into(),
        };
    }
    if !exact && lead(1) < 0.03 && lead(4) < 0.2 {
        return Confidence {
            level: "low",
            why: format!(
                "nothing stands out: the first {} files score within {:.0}% of each other and none defines a name the question gives. Try the names of functions, files or error messages from the code, or narrow the question to one behaviour",
                s.len().min(5),
                lead(4) * 100.0
            ),
        };
    }
    Confidence { level: "medium", why: "the first file leads, but on its words alone".into() }
}

fn hit(s: &Symbol) -> SymbolHit {
    SymbolHit {
        id: s.id.clone(),
        name: s.name.clone(),
        kind: s.kind.clone(),
        line: s.line,
        end_line: s.end_line,
        container: s.container.clone(),
        sig: s.sig.clone(),
    }
}

/// How well a symbol's name, container, declaration and doc line match the question.
fn symbol_score(s: &Symbol, q: &HashMap<u32, f32>) -> f32 {
    // In a fixed order, so the sum below is the same every time.
    let mut tf: BTreeMap<u32, f32> = BTreeMap::new();
    let mut len = 0.0;
    let mut add = |text: &str, w: f32| {
        each_term(text, |t, _| {
            let id = fnv(t);
            if q.contains_key(&id) {
                *tf.entry(id).or_default() += w;
            }
            len += w;
        });
    };
    add(&s.name, 3.0);
    if let Some(c) = &s.container {
        add(c, 1.0);
    }
    if let Some(sig) = &s.sig {
        add(sig, 1.0);
    }
    if let Some(d) = &s.doc {
        add(d, 1.0);
    }
    let norm = 0.5 + 0.5 * len / 12.0;
    tf.iter().map(|(t, &x)| q[t] * bm25(x / norm, K1)).sum()
}

pub(super) type TermsCell = OnceLock<FileTerms>;

/// A test file that is a test case: `test_x.py`, `x_test.go`, `x.test.ts`, `XTests.cs`, or any file
/// under `__tests__`. Other test files (conftest files, fixtures, helpers, factories) are the
/// infrastructure the tests run on.
fn is_test_case(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    file.starts_with("test_") && file != "test_utils.py" && file != "test_helpers.py"
        || file.ends_with("_test.py")
        || file == "tests.py"
        || file.ends_with("_test.go")
        || file.ends_with("_test.rs")
        || file.ends_with("_spec.rb")
        || file.ends_with("tests.cs")
        || file.ends_with("test.cs")
        || [".test.", ".spec.", ".e2e."].iter().any(|m| file.contains(m))
        || lower.split('/').any(|d| d == "__tests__")
}

/// Code beside the product: demos, examples, samples, playgrounds, benchmarks, stories.
fn is_aside_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    lower.split('/').rev().skip(1).any(|seg| {
        matches!(
            seg,
            "demo"
                | "demos"
                | "example"
                | "examples"
                | "sample"
                | "samples"
                | "playground"
                | "playgrounds"
                | "benchmark"
                | "benchmarks"
                | "bench"
                | "benches"
                | "stories"
                | "storybook"
        )
    }) || file.contains(".stories.")
}

#[cfg(test)]
mod tests;
