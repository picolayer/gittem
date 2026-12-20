//! Architecture docs checked against the code they describe (spec §19): references to files,
//! functions and commands that don't exist (K1), references a change breaks, with renames fixed
//! (K2), parts of the system no doc mentions (K7), and the docs that name a given file (K12).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::context_health::{Checker, as_repo_path, path_tokens, resolve_up};
use crate::git;
use crate::paths::dir_of;

/// Optional settings: which files are architecture docs.
pub const CONFIG: &str = ".gittem/docs.yaml";
const DEFAULT: &[&str] = &[
    "**/ARCHITECTURE.md",
    "architecture/**/*.md",
    "docs/architecture/**/*.md",
    "**/adr/**/*.md",
    "**/adrs/**/*.md",
    "**/decisions/**/*.md",
    "docs/design/**/*.md",
];
const MAX_UNDOCUMENTED: usize = 50;
/// Folders of docs that record a plan or a past moment (proposals, decisions, incidents) rather
/// than describe the system now: the code moving on doesn't make them wrong.
const RECORD_DIRS: &[&str] = &[
    "proposals",
    "proposal",
    "rfcs",
    "rfc",
    "adr",
    "adrs",
    "decisions",
    "incidents",
    "postmortems",
    "post-mortems",
    "retros",
    "archive",
    "archived",
];

#[derive(Deserialize, Default)]
#[serde(default)]
struct Config {
    docs: Vec<String>,
    records: Vec<String>,
}

fn config(root: &Path) -> Config {
    std::fs::read_to_string(root.join(CONFIG)).ok().and_then(|t| serde_yaml_ng::from_str(&t).ok()).unwrap_or_default()
}

fn globs(pats: &[String]) -> globset::GlobSet {
    let mut b = globset::GlobSetBuilder::new();
    for p in pats {
        if let Ok(g) = globset::Glob::new(p) {
            b.add(g);
        }
    }
    b.build().unwrap_or_else(|_| globset::GlobSet::empty())
}

/// Whether a doc records a plan or a past moment: in a proposals, decisions or incidents folder,
/// or matched by `records:` in the config.
fn is_record(doc: &str, records: &globset::GlobSet) -> bool {
    records.is_match(doc) || doc.split('/').rev().skip(1).any(|c| RECORD_DIRS.contains(&c.to_lowercase().as_str()))
}

#[derive(Debug, Clone, Serialize)]
pub struct Broken {
    pub doc: String,
    pub line: usize,
    /// path, command or name
    pub kind: &'static str,
    pub text: String,
}

/// A reference to a file or folder the change deletes or renames.
#[derive(Debug, Clone, Serialize)]
pub struct Breaks {
    pub doc: String,
    pub line: usize,
    /// As the doc writes it.
    pub written: String,
    /// What it named before the change.
    pub path: String,
    pub renamed_to: Option<String>,
    pub fixed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Undocumented {
    pub name: String,
    pub kind: String,
    pub root: String,
    pub files: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub docs: Vec<String>,
    /// Of those, the ones that record a plan or a past moment: not checked against the code.
    pub records: Vec<String>,
    pub broken: Vec<Broken>,
    /// With a base: the change's references broken by deleting or renaming files.
    pub breaks: Vec<Breaks>,
    /// With a base: docs the change edits. Their broken references count against it.
    pub touched: Vec<String>,
    /// Deployable units (services, apps, Lambdas, jobs) that no doc names.
    pub undocumented: Vec<Undocumented>,
    pub units: usize,
    pub base: Option<String>,
    pub note: Option<String>,
}

impl Report {
    /// Without a base everything counts; with one, only what the change breaks or touches.
    pub fn problems(&self) -> usize {
        if self.base.is_none() {
            return self.broken.len();
        }
        self.breaks.iter().filter(|b| !b.fixed).count()
            + self.broken.iter().filter(|b| self.touched.contains(&b.doc)).count()
    }
}

/// Tracked and untracked (not ignored) files.
fn files(root: &Path) -> Vec<String> {
    git::read(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .unwrap_or_default()
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(String::from)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The architecture docs: `docs:` globs in `.gittem/docs.yaml`, or the usual places.
pub fn select(root: &Path, files: &[String]) -> Vec<String> {
    let cfg = config(root);
    let pats: Vec<String> =
        if cfg.docs.is_empty() { DEFAULT.iter().map(|s| s.to_string()).collect() } else { cfg.docs };
    let set = globs(&pats);
    files
        .iter()
        .filter(|f| {
            (f.ends_with(".md") || f.ends_with(".mdx"))
                && !f.split('/').any(|c| c == "node_modules")
                && set.is_match(f.as_str())
        })
        .cloned()
        .collect()
}

/// A path-like reference in a doc: how it's written, and the repository path it names when it is
/// written relative to the doc (`../src/a.py`); otherwise the normalized path, which may be
/// relative to the doc, to the root, or the end of a longer path.
struct Ref {
    line: usize,
    written: String,
    exact: Option<String>,
    path: String,
}

fn references(doc: &str, text: &str) -> Vec<Ref> {
    let dir = dir_of(doc);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (i, raw) in text.lines().enumerate() {
        for tok in path_tokens(raw) {
            let t = tok.split(['#', '?']).next().unwrap_or(&tok).trim_end_matches(['.', ',', ';', ':', ')']);
            let (exact, path) = if t.starts_with("../") {
                match resolve_up(dir, t) {
                    Some(p) => (Some(p.clone()), p),
                    None => continue,
                }
            } else {
                match as_repo_path(&tok) {
                    Some(p) => (None, p),
                    None => continue,
                }
            };
            if seen.insert((i, path.clone())) {
                out.push(Ref { line: i + 1, written: t.trim_start_matches("./").to_string(), exact, path });
            }
        }
    }
    out
}

/// Whether a reference names `file` (a file or folder of the repository).
fn names(r: &Ref, doc_dir: &str, file: &str) -> bool {
    match &r.exact {
        Some(p) => p == file,
        None => {
            let p = &r.path;
            file == p || (!doc_dir.is_empty() && file == format!("{doc_dir}/{p}")) || file.ends_with(&format!("/{p}"))
        }
    }
}

/// `to` written relative to a file in `from_dir`.
fn relative(from_dir: &str, to: &str) -> String {
    let a: Vec<&str> = from_dir.split('/').filter(|c| !c.is_empty()).collect();
    let b: Vec<&str> = to.split('/').collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut out: Vec<&str> = vec![".."; a.len() - common];
    out.extend(&b[common..]);
    out.join("/")
}

/// How the doc should now write a reference to `old` that moved to `new`, keeping its style.
fn rewrite(r: &Ref, doc_dir: &str, old: &str, new: &str) -> String {
    if r.exact.is_some() {
        return relative(doc_dir, new);
    }
    // Written as the end of the path (`services/x.py` for `src/app/services/x.py`): keep the
    // same start if the new path shares it.
    let prefix = &old[..old.len().saturating_sub(r.path.len())];
    match new.strip_prefix(prefix) {
        Some(rest) if old.ends_with(&r.path) => rest.to_string(),
        _ => new.to_string(),
    }
}

/// What the change deletes and renames: (deleted, old → new), and the files it touches.
fn change(root: &Path, base_sha: &str) -> (HashSet<String>, BTreeMap<String, String>, HashSet<String>) {
    let mut deleted = HashSet::new();
    let mut renamed = BTreeMap::new();
    let mut touched = HashSet::new();
    let out = git::read(root, &["diff", "--name-status", "-M", "-z", base_sha]).unwrap_or_default();
    let mut it = out.split('\0').filter(|s| !s.is_empty());
    while let Some(st) = it.next() {
        match st.chars().next() {
            Some('R' | 'C') => {
                let (Some(a), Some(b)) = (it.next(), it.next()) else { break };
                if st.starts_with('R') {
                    renamed.insert(a.to_string(), b.to_string());
                }
                touched.insert(b.to_string());
            }
            Some('D') => {
                if let Some(a) = it.next() {
                    deleted.insert(a.to_string());
                }
            }
            Some(_) => {
                if let Some(a) = it.next() {
                    touched.insert(a.to_string());
                }
            }
            None => break,
        }
    }
    for f in git::read(root, &["ls-files", "-z", "--others", "--exclude-standard"])
        .unwrap_or_default()
        .split('\0')
        .filter(|f| !f.is_empty())
    {
        touched.insert(f.to_string());
    }
    (deleted, renamed, touched)
}

/// Where a folder went when every file under it moved the same way.
fn folder_moved(folder: &str, renamed: &BTreeMap<String, String>, deleted: &HashSet<String>) -> Option<String> {
    let pre = format!("{folder}/");
    if deleted.iter().any(|d| d.starts_with(&pre)) {
        return None;
    }
    let mut to: Option<String> = None;
    for (old, new) in renamed.range(pre.clone()..).take_while(|(o, _)| o.starts_with(&pre)) {
        let rest = &old[pre.len()..];
        let q = new.strip_suffix(rest)?.trim_end_matches('/').to_string();
        if to.as_ref().is_some_and(|t| *t != q) {
            return None;
        }
        to = Some(q);
    }
    to
}

pub struct Options<'a> {
    /// Compare the change with its base: what it breaks, and the docs it edits.
    pub change: bool,
    /// The base branch (default: the default branch).
    pub base: Option<&'a str>,
    pub fix: bool,
    /// Find units no doc mentions (needs the code index).
    pub units: bool,
}

/// What a change breaks in the docs: their references to files it deletes or renames. Most
/// changes delete and rename nothing, and then this is one `git diff` against the base, with no
/// walk of the repository or its docs.
pub fn breaks(root: &Path, idx: Option<&crate::index::CodeIndex>, base: Option<&str>) -> Result<Vec<Breaks>> {
    let b = crate::checks::resolve_base(root, base, None);
    let Some(sha) = b.base_sha else { return Ok(vec![]) };
    let (deleted, renamed, _) = change(root, &sha);
    if deleted.is_empty() && renamed.is_empty() {
        return Ok(vec![]);
    }
    Ok(check(root, idx, &Options { change: true, base, fix: false, units: false })?.breaks)
}

pub fn check(root: &Path, idx: Option<&crate::index::CodeIndex>, o: &Options) -> Result<Report> {
    let all = files(root);
    let mut r = Report { docs: select(root, &all), ..Default::default() };
    if r.docs.is_empty() {
        r.note = Some(format!(
            "no architecture docs found (ARCHITECTURE.md, architecture/, docs/architecture/, adr/); list yours as `docs:` globs in {CONFIG}"
        ));
        return Ok(r);
    }
    let recs = globs(&config(root).records);
    r.records = r.docs.iter().filter(|d| is_record(d, &recs)).cloned().collect();
    let mut texts: BTreeMap<String, String> = r
        .docs
        .iter()
        .filter(|d| !r.records.contains(d))
        .map(|d| (d.clone(), std::fs::read_to_string(root.join(d)).unwrap_or_default()))
        .collect();
    let t = std::time::Instant::now();
    let checker = Checker::new(root, idx);
    tracing::debug!("docs: repository scanned in {} ms", t.elapsed().as_millis());

    // K2: what the change breaks, before K1 so fixed references aren't reported as broken.
    if o.change || o.base.is_some() || o.fix {
        let b = crate::checks::resolve_base(root, o.base, None);
        let Some(sha) = b.base_sha.clone() else { bail!("no base to compare with: {}", b.note.unwrap_or_default()) };
        r.base = Some(b.base.unwrap_or(sha.clone()));
        let (deleted, renamed, touched) = change(root, &sha);
        r.touched = r.docs.iter().filter(|d| touched.contains(*d)).cloned().collect();
        let gone: Vec<&String> = deleted.iter().chain(renamed.keys()).collect();
        for (doc, text) in texts.iter_mut() {
            let dir = dir_of(doc).to_string();
            let mut edits: Vec<(usize, String, String)> = Vec::new();
            for rf in references(doc, text) {
                let present = match &rf.exact {
                    Some(p) => checker.exists(p),
                    None => checker.resolves(&dir, &rf.path),
                };
                if present {
                    continue;
                }
                // The file itself, or a folder the change emptied.
                let hit = gone.iter().find(|g| names(&rf, &dir, g)).map(|g| (g.to_string(), renamed.get(*g).cloned()));
                let hit = hit.or_else(|| {
                    let folder = rf.exact.clone().unwrap_or_else(|| rf.path.clone());
                    let under = gone
                        .iter()
                        .find(|g| g.starts_with(&format!("{folder}/")) || g.contains(&format!("/{folder}/")))?;
                    let full = &under[..under.find(&format!("{folder}/"))? + folder.len()];
                    Some((full.to_string(), folder_moved(full, &renamed, &deleted)))
                });
                let Some((path, renamed_to)) = hit else { continue };
                let fixed = o.fix && renamed_to.is_some();
                if let (true, Some(new)) = (fixed, &renamed_to) {
                    edits.push((rf.line, rf.written.clone(), rewrite(&rf, &dir, &path, new)));
                }
                r.breaks.push(Breaks { doc: doc.clone(), line: rf.line, written: rf.written, path, renamed_to, fixed });
            }
            if !edits.is_empty() {
                let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
                // Longest first, so `a/b.py` isn't rewritten inside `src/a/b.py`.
                edits.sort_by_key(|e| std::cmp::Reverse(e.1.len()));
                for (no, from, to) in &edits {
                    if let Some(l) = lines.get_mut(no - 1) {
                        *l = l.replace(from.as_str(), to);
                    }
                }
                *text = lines.join("\n");
                std::fs::write(root.join(doc), text.as_bytes())?;
            }
        }
    }

    // K1: references that don't exist.
    let t = std::time::Instant::now();
    let pairs: Vec<(&str, &str)> = texts.iter().map(|(d, t)| (d.as_str(), t.as_str())).collect();
    for ((doc, _), s) in pairs.iter().zip(checker.stale(&pairs)) {
        for (kind, refs) in [("path", s.paths), ("command", s.commands), ("name", s.names)] {
            r.broken.extend(refs.into_iter().map(|x| Broken {
                doc: doc.to_string(),
                line: x.line,
                kind,
                text: x.text,
            }));
        }
    }

    // A reference the change breaks is reported once, as such.
    let breaks: HashSet<(&str, usize, &str)> =
        r.breaks.iter().map(|b| (b.doc.as_str(), b.line, b.written.as_str())).collect();
    let broken = std::mem::take(&mut r.broken);
    r.broken = broken
        .into_iter()
        .filter(|b| !breaks.iter().any(|(d, l, w)| *d == b.doc && *l == b.line && b.text.contains(&format!("`{w}`"))))
        .collect();
    tracing::debug!("docs: references checked in {} ms", t.elapsed().as_millis());

    // K7: units of the services map no doc names, by folder or by name.
    if let (true, Some(idx)) = (o.units, idx) {
        let t = std::time::Instant::now();
        let topo = crate::topology::build(root, idx);
        tracing::debug!("docs: services map built in {} ms", t.elapsed().as_millis());
        let joined = texts.values().map(|t| t.to_lowercase()).collect::<Vec<_>>().join("\n");
        r.units = topo.units.len();
        // Each unit's name (as written, with `_` or spaces for `-`) and folder, found in one pass.
        let mut pats: Vec<(usize, bool, String)> = Vec::new();
        for (i, u) in topo.units.iter().enumerate() {
            let name = u.name.to_lowercase();
            for v in [name.clone(), name.replace('-', "_"), name.replace(['-', '_'], " ")] {
                if v.len() >= 3 && !pats.iter().any(|(j, w, p)| *j == i && *w && *p == v) {
                    pats.push((i, true, v));
                }
            }
            if !u.root.is_empty() {
                pats.push((i, false, u.root.to_lowercase()));
            }
        }
        let mut named: HashSet<usize> = HashSet::new();
        if let Ok(ac) = aho_corasick::AhoCorasick::new(pats.iter().map(|p| p.2.as_str())) {
            let text = joined.as_bytes();
            let edge = |b: Option<&u8>| b.is_none_or(|b| !(b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-'));
            for m in ac.find_overlapping_iter(text) {
                let (unit, word, _) = &pats[m.pattern().as_usize()];
                if !*word || (edge(m.start().checked_sub(1).and_then(|i| text.get(i))) && edge(text.get(m.end()))) {
                    named.insert(*unit);
                }
            }
        }
        for (i, u) in topo.units.iter().enumerate() {
            if !named.contains(&i) {
                r.undocumented.push(Undocumented {
                    name: u.name.clone(),
                    kind: u.kind.clone(),
                    root: u.root.clone(),
                    files: u.files,
                });
            }
        }
        r.undocumented.sort_by(|a, b| b.files.cmp(&a.files).then(a.name.cmp(&b.name)));
    }
    Ok(r)
}

/// The docs that name `path` (a file or folder), with the lines that do.
pub fn naming(root: &Path, path: &str) -> Vec<(String, Vec<usize>)> {
    DocIndex::build(root).naming(path)
}

/// Every architecture doc's path references, read once, for answering "which docs name this
/// file" many times (the hub keeps one per project).
pub struct DocIndex {
    docs: Vec<(String, String, Vec<Ref>)>,
}

impl DocIndex {
    /// The docs it read, repo-relative.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.docs.iter().map(|d| d.0.as_str())
    }

    pub fn build(root: &Path) -> DocIndex {
        let docs = select(root, &files(root))
            .into_iter()
            .map(|doc| {
                let text = std::fs::read_to_string(root.join(&doc)).unwrap_or_default();
                let refs = references(&doc, &text);
                let dir = dir_of(&doc).to_string();
                (doc, dir, refs)
            })
            .collect();
        DocIndex { docs }
    }

    /// The docs that name `path` (a file or folder), with the lines that do.
    pub fn naming(&self, path: &str) -> Vec<(String, Vec<usize>)> {
        self.naming_where(path, |_| true)
    }

    /// The docs that name the file itself, or a folder that holds it when `folder_ok` accepts
    /// that folder (as the doc writes it): a doc about all of `src/` says little about one file.
    pub fn naming_where(&self, path: &str, folder_ok: impl Fn(&str) -> bool) -> Vec<(String, Vec<usize>)> {
        let path = path.trim_start_matches("./").trim_end_matches('/');
        let mut out = Vec::new();
        for (doc, dir, refs) in &self.docs {
            let mut lines: Vec<usize> = refs
                .iter()
                .filter(|r| match ref_names(r, dir, path) {
                    Some(true) => true,
                    Some(false) => folder_ok(r.exact.as_deref().unwrap_or(&r.path)),
                    None => false,
                })
                .map(|r| r.line)
                .collect();
            lines.dedup();
            if !lines.is_empty() {
                out.push((doc.clone(), lines));
            }
        }
        out
    }
}

/// Whether a reference names `path`: Some(true) the path itself, Some(false) a folder that holds
/// it (or something inside the folder asked about), None not at all.
fn ref_names(r: &Ref, dir: &str, path: &str) -> Option<bool> {
    let f = r.exact.clone().unwrap_or_else(|| r.path.clone());
    if names(r, dir, path) {
        return Some(true);
    }
    let folder = path.starts_with(&format!("{f}/"))
        || path.contains(&format!("/{f}/"))
        || f.starts_with(&format!("{path}/"))
        || (r.exact.is_none()
            && format!("/{path}/").contains(&format!("/{}/", f.split('/').next().unwrap_or(&f)))
            && {
                // Written relative to a package (`services/x.py`): inside if the asked path ends
                // with the folders it starts with.
                let first = f.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                !first.is_empty() && (path == first || path.ends_with(&format!("/{first}")))
            });
    folder.then_some(false)
}

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Check architecture docs against the code: references to files, functions and commands that
    /// don't exist, references this change breaks, and services, apps and Lambdas no doc names.
    Check {
        /// Compare with this branch: only what the change breaks or the docs it edits count.
        #[arg(long)]
        base: Option<String>,
        /// Rewrite references to files the change renamed.
        #[arg(long)]
        fix: bool,
        #[arg(long)]
        json: bool,
    },
    /// The docs that name a file or folder.
    For {
        path: String,
        #[arg(long)]
        json: bool,
    },
}

pub fn run(repo: &Path, cmd: Option<Cmd>) -> Result<i32> {
    let root = crate::up::git_root(repo).unwrap_or_else(|| repo.to_path_buf());
    match cmd.unwrap_or(Cmd::Check { base: None, fix: false, json: false }) {
        Cmd::For { path, json } => {
            let docs = naming(&root, &path);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &docs.iter().map(|(d, l)| serde_json::json!({"doc": d, "lines": l})).collect::<Vec<_>>()
                    )?
                );
            } else if docs.is_empty() {
                println!("no architecture doc names {path}");
            } else {
                for (d, l) in &docs {
                    println!("{d}:{}", l.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(","));
                }
            }
            Ok(0)
        }
        Cmd::Check { base, fix, json } => {
            let t0 = std::time::Instant::now();
            let change = base.is_some() || fix;
            let o = Options { change, base: base.as_deref(), fix, units: !change };
            // A change needs the index only to look up names in the docs it edits; the whole
            // tree needs it for names everywhere and for the services map.
            let r = if change {
                let mut r = check(&root, None, &o)?;
                if !r.touched.is_empty() {
                    let idx = crate::index::CodeIndex::build(&root)?;
                    r.broken = check(&root, Some(&idx), &Options { fix: false, ..o })?.broken;
                }
                r
            } else {
                let idx = crate::index::CodeIndex::build(&root)?;
                check(&root, Some(&idx), &o)?
            };
            eprintln!("gm docs: {} ms", t0.elapsed().as_millis());
            let n = r.problems();
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
                return Ok(if n > 0 { 1 } else { 0 });
            }
            if let Some(note) = &r.note {
                println!("{note}");
                return Ok(0);
            }
            if r.records.is_empty() {
                println!("{} architecture docs", r.docs.len());
            } else {
                println!(
                    "{} architecture docs; {} of them proposals, decisions or incident records, not checked against today's code",
                    r.docs.len(),
                    r.records.len()
                );
            }
            if let Some(b) = &r.base {
                for x in &r.breaks {
                    let what = match (&x.renamed_to, x.fixed) {
                        (Some(t), true) => format!("renamed to {t}: fixed"),
                        (Some(t), false) => format!("renamed to {t} (--fix rewrites it)"),
                        (None, _) => "deleted".into(),
                    };
                    println!("  breaks  {}:{}  `{}`  {what}", x.doc, x.line, x.written);
                }
                let mine: Vec<&Broken> = r.broken.iter().filter(|x| r.touched.contains(&x.doc)).collect();
                for x in &mine {
                    println!("  broken  {}:{}  {}", x.doc, x.line, x.text);
                }
                println!(
                    "against {b}: {} reference(s) the change breaks, {} broken in the {} doc(s) it edits; {} broken elsewhere",
                    r.breaks.iter().filter(|x| !x.fixed).count(),
                    mine.len(),
                    r.touched.len(),
                    r.broken.len() - mine.len()
                );
            } else {
                let mut by_doc: BTreeMap<&str, Vec<&Broken>> = BTreeMap::new();
                for x in &r.broken {
                    by_doc.entry(&x.doc).or_default().push(x);
                }
                for (d, xs) in &by_doc {
                    println!("{d}");
                    for x in xs {
                        println!("  {:>4}  {:<7} {}", x.line, x.kind, x.text);
                    }
                }
                println!(
                    "{} broken reference(s) in {} of {} docs",
                    r.broken.len(),
                    by_doc.len(),
                    r.docs.len() - r.records.len()
                );
            }
            if !r.undocumented.is_empty() {
                println!("\n{} of {} units no doc names:", r.undocumented.len(), r.units);
                for u in r.undocumented.iter().take(MAX_UNDOCUMENTED) {
                    println!(
                        "  {:<12} {:<32} {} ({} files)",
                        u.kind,
                        u.name,
                        if u.root.is_empty() { "." } else { &u.root },
                        u.files
                    );
                }
            }
            Ok(if n > 0 { 1 } else { 0 })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn g(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "init.defaultBranch=main",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn paths() {
        assert_eq!(relative("architecture", "src/app/x.py"), "../src/app/x.py");
        assert_eq!(relative("", "src/x.py"), "src/x.py");
        assert_eq!(relative("docs/arch", "docs/other.md"), "../other.md");
    }

    #[test]
    fn broken_renamed_and_naming() {
        let t = std::env::temp_dir().join(format!("gm-docs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("src/app/services")).unwrap();
        std::fs::create_dir_all(t.join("architecture")).unwrap();
        g(&t, &["init", "-q"]);
        std::fs::write(t.join("src/app/services/ingest.py"), "def flush():\n    pass\n").unwrap();
        std::fs::write(t.join("src/app/services/old.py"), "x = 1\n").unwrap();
        // A proposal names code that doesn't exist yet: not a broken reference.
        std::fs::create_dir_all(t.join("architecture/proposals")).unwrap();
        std::fs::write(
            t.join("architecture/proposals/next.md"),
            "Add `src/app/services/future.py` with `plan_ahead()`.\n",
        )
        .unwrap();
        std::fs::write(
            t.join("architecture/ingest.md"),
            "# Ingest\n\nSee [the service](../src/app/services/ingest.py) and `services/ingest.py`.\nThe old one: `src/app/services/old.py`.\nGone long ago: `src/app/gone.py`.\n",
        )
        .unwrap();
        g(&t, &["add", "."]);
        g(&t, &["commit", "-qm", "base"]);
        g(&t, &["checkout", "-qb", "move"]);
        g(&t, &["mv", "src/app/services/ingest.py", "src/app/services/ingestion.py"]);
        g(&t, &["rm", "-q", "src/app/services/old.py"]);

        // Without a base: every broken reference.
        let r = check(&t, None, &Options { change: false, base: None, fix: false, units: false }).unwrap();
        assert_eq!(r.docs, vec!["architecture/ingest.md", "architecture/proposals/next.md"]);
        assert_eq!(r.records, vec!["architecture/proposals/next.md"]);
        assert!(r.broken.iter().all(|b| b.doc == "architecture/ingest.md"), "{r:?}");
        let lines: Vec<usize> = r.broken.iter().map(|b| b.line).collect();
        assert!(lines.contains(&3) && lines.contains(&4) && lines.contains(&5), "{r:?}");

        // Against main: the rename and the deletion are the change's; the old breakage isn't.
        let r = check(&t, None, &Options { change: true, base: Some("main"), fix: false, units: false }).unwrap();
        let got: Vec<(&str, Option<&str>)> =
            r.breaks.iter().map(|b| (b.written.as_str(), b.renamed_to.as_deref())).collect();
        assert!(got.contains(&("../src/app/services/ingest.py", Some("src/app/services/ingestion.py"))), "{got:?}");
        assert!(got.contains(&("services/ingest.py", Some("src/app/services/ingestion.py"))), "{got:?}");
        assert!(got.contains(&("src/app/services/old.py", None)), "{got:?}");
        assert!(!got.iter().any(|g| g.0.contains("gone")), "{got:?}");
        assert_eq!(r.problems(), 3);
        assert!(r.broken.iter().all(|b| b.line == 5), "broken once, as breaks: {r:?}");
        // The stop's question, alone: the same breaks.
        let alone: Vec<(String, usize)> =
            breaks(&t, None, Some("main")).unwrap().into_iter().map(|b| (b.written, b.line)).collect();
        assert_eq!(alone, r.breaks.iter().map(|b| (b.written.clone(), b.line)).collect::<Vec<_>>());
        // Against itself the change deletes and renames nothing: nothing to read.
        let head = crate::git::read_trimmed(&t, &["rev-parse", "HEAD"]).unwrap();
        g(&t, &["stash", "-q", "-u"]);
        assert!(breaks(&t, None, Some(&head)).unwrap().is_empty());
        g(&t, &["stash", "pop", "-q"]);

        // --fix rewrites the renamed references in the doc's own style.
        let r = check(&t, None, &Options { change: true, base: Some("main"), fix: true, units: false }).unwrap();
        assert_eq!(r.problems(), 1, "only the deletion is left: {r:?}");
        let doc = std::fs::read_to_string(t.join("architecture/ingest.md")).unwrap();
        assert!(
            doc.contains("](../src/app/services/ingestion.py)") && doc.contains("`services/ingestion.py`"),
            "{doc}"
        );

        // Which docs name a file, or a folder that holds it.
        assert_eq!(naming(&t, "src/app/services/ingestion.py"), vec![("architecture/ingest.md".to_string(), vec![3])]);
        // A folder: docs naming anything in it (and the proposal planning a file there).
        let in_folder: Vec<String> = naming(&t, "src/app/services").into_iter().map(|(d, _)| d).collect();
        assert_eq!(in_folder, vec!["architecture/ingest.md", "architecture/proposals/next.md"]);
        let _ = std::fs::remove_dir_all(&t);
    }

    /// A product name with a dot isn't a path, and a library's API that a doc explains isn't
    /// missing code; a path and a function that really are gone are still reported.
    #[test]
    fn product_names_and_library_apis_are_not_broken() {
        let t = std::env::temp_dir().join(format!("gm-docs-lib-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(t.join("src/app")).unwrap();
        std::fs::create_dir_all(t.join("architecture")).unwrap();
        g(&t, &["init", "-q"]);
        std::fs::write(t.join("src/app/handler.py"), "import tracing_sdk\n\ndef handle():\n    pass\n").unwrap();
        std::fs::create_dir_all(t.join("src/Billing.Api")).unwrap();
        std::fs::write(t.join("src/Billing.Api/Program.cs"), "class Program {}\n").unwrap();
        let sdk = t.join(".venv/lib/python3.12/site-packages/tracing_sdk");
        std::fs::create_dir_all(&sdk).unwrap();
        std::fs::write(sdk.join("api.py"), "def resume_trace(headers):\n    pass\n").unwrap();
        std::fs::write(t.join(".gitignore"), ".venv/\n").unwrap();
        std::fs::write(
            t.join("architecture/tracing.md"),
            "# Tracing\n\nThe dashboard deploys on Vercel/Next.js (a Node/pnpm/Next.js build).\nThe tracing_sdk wraps `handle()`: it calls `resume_trace()` per request.\nOld: `src/app/legacy.py` and `drain_queue()`.\nThe firmware's `Source/radio/link.c` is another repository's; `Billing.API/Program.cs` is ours.\n",
        )
        .unwrap();
        let idx = crate::index::CodeIndex::build(&t).unwrap();
        let r = check(&t, Some(&idx), &Options { change: false, base: None, fix: false, units: false }).unwrap();
        let texts: Vec<&str> = r.broken.iter().map(|b| b.text.as_str()).collect();
        assert!(!texts.iter().any(|x| x.contains("Next.js")), "{texts:?}");
        assert!(!texts.iter().any(|x| x.contains("resume_trace")), "{texts:?}");
        assert!(texts.iter().any(|x| x.contains("`src/app/legacy.py` doesn't exist")), "{texts:?}");
        assert!(texts.iter().any(|x| x.contains("`drain_queue` isn't in the code")), "{texts:?}");
        assert!(texts.iter().any(|x| x.contains("`Billing.API/Program.cs` doesn't exist")), "{texts:?}");
        assert_eq!(r.broken.len(), 3, "{texts:?}");
        let _ = std::fs::remove_dir_all(&t);
    }
}
