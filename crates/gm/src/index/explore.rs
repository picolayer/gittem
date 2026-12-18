//! Find the code for a question or an issue: ranked full-text search over the code index.
//!
//! The question is prose mixed with names, paths, modules and tracebacks. Each file gets:
//! - a BM25F score over four fields: its path, the names it defines, its declarations and doc
//!   lines, and its whole text;
//! - the score of its best-matching symbol, so one function that matches several words counts
//!   for more than the same words spread over a long file;
//! - boosts for what the question names exactly: a file path, a dotted module, `Class.method`,
//!   an identifier the file defines;
//! - a short random walk over the dependency graph from the best files, which lifts the code
//!   they use and are used by.
//!
//! Test files come after code unless the question is about tests, and so do demos, examples and
//! benchmarks unless it's about them. Each result says why it is
//! there. No model is involved: the same tree and question give the same answer.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;

use super::{CodeIndex, Parsed, Symbol, is_test_path};

mod question;
mod words;

use question::read_question;
use words::{each_term, fnv};

/// Fields of a file: its path, the names it defines, declarations and doc lines, its text.
const FIELDS: usize = 4;
const WEIGHT: [f32; FIELDS] = [2.0, 3.0, 1.0, 1.0];
const B: [f32; FIELDS] = [0.3, 0.5, 0.5, 0.75];
const K1: f32 = 1.2;

/// One file's search terms: (term, count per field), sorted by term, and each field's length.
pub(crate) struct FileTerms {
    terms: Vec<(u32, [u8; FIELDS])>,
    len: [u32; FIELDS],
}

impl FileTerms {
    fn get(&self, t: u32) -> Option<&[u8; FIELDS]> {
        self.terms.binary_search_by_key(&t, |x| x.0).ok().map(|i| &self.terms[i].1)
    }
}

/// Document frequencies and average field lengths over the files of one index snapshot.
pub(crate) struct TextIndex {
    df: HashMap<u32, u32>,
    avg: [f32; FIELDS],
    n: usize,
    /// file → (neighbour file, weight), both directions of the dependency edges.
    adj: Vec<Vec<(u32, f32)>>,
}

fn file_terms(p: &Parsed) -> FileTerms {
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
    for s in p.syms.iter().filter(|s| !matches!(s.kind.as_str(), "const" | "variable")) {
        each_term(&s.name, |t, _| add(1, t));
        if let Some(sig) = &s.sig {
            each_term(sig, |t, _| add(2, t));
        }
        if let Some(doc) = &s.doc {
            each_term(doc, |t, _| add(2, t));
        }
    }
    each_term(&p.content, |t, _| add(3, t));
    let mut terms: Vec<(u32, [u8; FIELDS])> = m.into_iter().collect();
    terms.sort_unstable_by_key(|x| x.0);
    terms.shrink_to_fit();
    FileTerms { terms, len }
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
            for &(t, _) in &ft.terms {
                *df.entry(t).or_default() += 1;
            }
            for (f, l) in ft.len.iter().enumerate() {
                total[f] += *l as f64;
            }
        }
        let n = parsed.len().max(1);
        let avg = std::array::from_fn(|f| ((total[f] / n as f64) as f32).max(1.0));
        let mut adj: Vec<Vec<(u32, f32)>> = vec![Vec::new(); parsed.len()];
        for (&(from, to), &w) in &idx.edges {
            let w = (1.0 + w as f32).ln();
            adj[from].push((to as u32, w));
            adj[to].push((from as u32, w));
        }
        TextIndex { df, avg, n, adj }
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

#[derive(Debug, Clone, Serialize)]
pub struct Explored {
    /// The search terms that weighed most, best first.
    pub terms: Vec<String>,
    pub files: Vec<FileHit>,
    /// The code of the best symbols, verbatim, within the budget.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub code: String,
    /// Files the question named that aren't in the index.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_found: Vec<String>,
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
        let q = read_question(question);
        let qterms: Vec<(u32, f32)> =
            q.terms.iter().map(|t| (t.id, t.weight * ti.idf(t.id))).filter(|x| x.1 > 0.0).collect();
        let mut top_terms: Vec<(f32, &str)> = q
            .terms
            .iter()
            .filter(|t| ti.df.contains_key(&t.id))
            .map(|t| (t.weight * ti.idf(t.id), t.text.as_str()))
            .collect();
        top_terms.sort_by(|a, b| b.0.total_cmp(&a.0));

        // 1. BM25F over every file.
        let nf = self.parsed.len();
        let mut text = vec![0f32; nf];
        for (fi, p) in self.parsed.iter().enumerate() {
            let Some(ft) = p.terms.get() else { continue };
            let norm: [f32; FIELDS] = std::array::from_fn(|f| 1.0 - B[f] + B[f] * ft.len[f] as f32 / ti.avg[f]);
            let mut s = 0.0;
            for &(t, w) in &qterms {
                if let Some(tf) = ft.get(t) {
                    let x: f32 = (0..FIELDS).map(|f| WEIGHT[f] * tf[f] as f32 / norm[f]).sum();
                    s += w * bm25(x, K1);
                }
            }
            text[fi] = s;
        }
        let max_text = text.iter().cloned().fold(0.0, f32::max).max(1e-6);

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
        for (k, name) in q.idents.iter().enumerate().take(40) {
            let defs: HashSet<usize> = self.defining_files(name);
            if defs.is_empty() || defs.len() > 6 {
                continue;
            }
            // Earlier mentions are usually the subject; later ones context.
            let w = 0.35 / (defs.len() as f32).sqrt() * if k < 10 { 1.0 } else { 0.6 };
            for f in defs {
                boost[f] += w;
                let e = why.entry(f).or_default();
                if e.len() < 6 {
                    e.push(format!("defines {name}"));
                }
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
            let mut syms: Vec<(f32, usize)> = p
                .syms
                .iter()
                .enumerate()
                .filter(|(_, s)| !matches!(s.kind.as_str(), "const" | "variable"))
                .map(|(i, s)| (symbol_score(s, &qmap), i))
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
        for _ in 0..8 {
            let mut next: Vec<f32> = seed.iter().map(|s| (1.0 - ALPHA) * s).collect();
            for (f, &rf) in r.iter().enumerate() {
                if rf == 0.0 || ti.adj[f].is_empty() {
                    continue;
                }
                let total: f32 = ti.adj[f].iter().map(|x| x.1).sum();
                for &(g, w) in &ti.adj[f] {
                    next[g as usize] += ALPHA * rf * w / total;
                }
            }
            r = next;
        }
        let max_r = r.iter().cloned().fold(0.0, f32::max).max(1e-9);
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
        // question is about them.
        let tests_asked = opt.tests;
        let asides_asked = q.terms.iter().any(|t| {
            ["demo", "example", "sample", "playground", "bench", "stories", "storybook"]
                .iter()
                .any(|w| t.text.starts_with(w))
        });
        let mut order: Vec<usize> = (0..nf).filter(|&f| score[f] > 0.0).collect();
        for &f in &order {
            if (!tests_asked && is_test_path(&self.parsed[f].path))
                || (!asides_asked && is_aside_path(&self.parsed[f].path))
            {
                score[f] *= 0.35;
            }
        }
        order.sort_by(|&a, &b| score[b].total_cmp(&score[a]).then(a.cmp(&b)));
        order.truncate(opt.limit);

        let mut files = Vec::with_capacity(order.len());
        for &f in &order {
            let p = &self.parsed[f];
            let ft = p.terms.get();
            let mut matched: Vec<(f32, &str)> = q
                .terms
                .iter()
                .filter(|t| ft.is_some_and(|ft| ft.get(t.id).is_some()))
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
        Explored { terms: top_terms.iter().take(12).map(|x| x.1.to_string()).collect(), files, code, not_found }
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
    let mut tf: HashMap<u32, f32> = HashMap::new();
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
mod tests {
    use super::*;

    #[test]
    fn asides_are_demos_examples_and_benchmarks() {
        assert!(
            is_aside_path("demo/people/profile.tsx")
                && is_aside_path("examples/misc/plot.py")
                && is_aside_path("benches/sync.rs")
                && is_aside_path("src/Button.stories.tsx")
        );
        assert!(
            !is_aside_path("src/diff/index.js")
                && !is_aside_path("examples.py")
                && !is_aside_path("src/sample_weight.py")
        );
    }

    #[test]
    fn finds_the_file_for_an_issue() {
        let t = std::env::temp_dir().join(format!("gm-explore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("app/db")).unwrap();
        std::fs::create_dir_all(t.join("app/web")).unwrap();
        std::fs::create_dir_all(t.join("tests")).unwrap();
        std::fs::write(
            t.join("app/db/query.py"),
            "class QuerySet:\n    def bulk_create(self, objs, batch_size=None):\n        \"\"\"Insert many rows at once.\"\"\"\n        return self._batched_insert(objs, batch_size)\n",
        )
        .unwrap();
        std::fs::write(
            t.join("app/web/views.py"),
            "from app.db.query import QuerySet\n\ndef index(request):\n    return render(request, 'index.html')\n",
        )
        .unwrap();
        std::fs::write(
            t.join("app/web/forms.py"),
            "class Form:\n    def clean(self):\n        return self.cleaned_data\n",
        )
        .unwrap();
        std::fs::write(t.join("tests/test_query.py"), "from app.db.query import QuerySet\n\ndef test_bulk_create_batch_size():\n    QuerySet().bulk_create([], batch_size=2)\n").unwrap();
        let idx = CodeIndex::build(&t).unwrap();
        let r = idx.explore(
            "bulk_create ignores the batch size when inserting rows",
            &Options { limit: 5, budget: 2000, tests: false },
        );
        assert_eq!(r.files[0].path, "app/db/query.py", "{:#?}", r.files);
        assert_eq!(r.files[0].symbols[0].name, "bulk_create");
        assert!(r.code.contains("def bulk_create"), "{}", r.code);
        let test_rank = r.files.iter().position(|f| f.path == "tests/test_query.py");
        assert!(test_rank.is_none_or(|k| k > 0));
        // A path from a traceback on another machine still finds the file.
        let r = idx.explore(
            "Crash in /home/x/venv/lib/site-packages/app/db/query.py line 4",
            &Options { limit: 3, budget: 0, tests: false },
        );
        assert_eq!(r.files[0].path, "app/db/query.py");
        assert!(r.files[0].why.iter().any(|w| w.starts_with("named:")), "{:?}", r.files[0].why);
        let _ = std::fs::remove_dir_all(&t);
    }
}
