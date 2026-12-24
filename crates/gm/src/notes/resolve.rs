//! Resolving notes against the code: whether each is current, moved, changed or orphaned, and
//! where its anchor is now.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;
use tree_sitter::Point;

use super::print::{Print, Tsx, blocks_in, is_block, parse, print_of, print_text, select, short, similarity, steps_to};
use super::{Anchor, Note, Places, Step};
use crate::index::{CodeIndex, Lang, Symbol};

mod blocks;

/// How close two versions of a symbol's code must be (share of matching minhashes) for a symbol
/// of the same name in another file to count as the same one, moved and edited.
const SIMILAR: f32 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Current,
    Moved,
    Changed,
    Orphaned,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Current => "current",
            State::Moved => "moved",
            State::Changed => "needs a look",
            State::Orphaned => "orphaned",
        }
    }
}

impl Resolved {
    /// Whether a note belongs in the notes for a file or folder.
    pub fn concerns(&self, note: &Note, path: &str) -> bool {
        note.concerns(path) || self.places.as_ref().is_some_and(|p| p.within(path))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Resolved {
    pub id: String,
    pub anchor: String,
    pub state: State,
    /// Where the anchor is now, when it moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    /// The code it now points at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    pub why: String,
    /// Where a note on a pattern, a table or the like applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub places: Option<Places>,
    #[serde(skip)]
    pub print: Option<Print>,
}

/// Resolves notes against the code: an index for names and files, file text from the index or
/// from given overrides (an agent's unsaved view), and git for renames.
pub struct Resolver<'a> {
    pub root: &'a Path,
    pub idx: &'a CodeIndex,
    pub overrides: HashMap<String, String>,
    /// Read files from the checkout before the index (a worktree the index isn't of).
    pub disk: bool,
    parsed: HashMap<String, Option<Tsx>>,
    renames: HashMap<String, HashMap<String, String>>,
}

impl<'a> Resolver<'a> {
    pub fn new(root: &'a Path, idx: &'a CodeIndex) -> Self {
        Resolver { root, idx, overrides: HashMap::new(), disk: false, parsed: HashMap::new(), renames: HashMap::new() }
    }

    fn text(&self, path: &str) -> Option<String> {
        if let Some(t) = self.overrides.get(path) {
            return Some(t.clone());
        }
        if self.disk {
            return std::fs::read_to_string(self.root.join(path)).ok();
        }
        self.idx
            .file_content(path)
            .map(|c| c.to_string())
            .or_else(|| std::fs::read_to_string(self.root.join(path)).ok())
    }

    pub(super) fn exists(&self, path: &str) -> bool {
        if self.disk {
            return self.overrides.contains_key(path) || self.root.join(path).is_file();
        }
        self.overrides.contains_key(path) || self.idx.has_file(path) || self.root.join(path).is_file()
    }

    pub(super) fn tsx(&mut self, path: &str) -> Option<&Tsx> {
        if !self.parsed.contains_key(path) {
            let t = Lang::from_path(Path::new(path)).and_then(|l| self.text(path).and_then(|s| parse(l, path, s)));
            self.parsed.insert(path.to_string(), t);
        }
        self.parsed.get(path).and_then(|t| t.as_ref())
    }

    /// Files git saw renamed since `at`, and since the last commit (for a note written before
    /// its code was committed): old → new.
    fn renamed(&mut self, at: Option<&str>) -> HashMap<String, String> {
        let mut m = self.renamed_since("HEAD");
        if let Some(at) = at {
            m.extend(self.renamed_since(at));
        }
        m
    }

    fn renamed_since(&mut self, at: &str) -> HashMap<String, String> {
        if let Some(r) = self.renames.get(at) {
            return r.clone();
        }
        let mut m = HashMap::new();
        let out = crate::git::read_command(self.root).args(["diff", "-M", "--name-status", "-z", at]).output();
        if let Some(o) = out.ok().filter(|o| o.status.success()) {
            let s = String::from_utf8_lossy(&o.stdout).into_owned();
            let mut it = s.split('\0').filter(|x| !x.is_empty());
            while let Some(st) = it.next() {
                if st.starts_with('R') || st.starts_with('C') {
                    let (Some(a), Some(b)) = (it.next(), it.next()) else { break };
                    if st.starts_with('R') {
                        m.insert(a.to_string(), b.to_string());
                    }
                } else {
                    it.next();
                }
            }
        }
        self.renames.insert(at.to_string(), m.clone());
        m
    }

    /// The print a note would get for `anchor` as the code is now, and the lines it covers.
    pub fn print_now(&mut self, anchor: &Anchor, watch: Option<&str>) -> Option<(Print, Option<Lines>)> {
        match anchor {
            Anchor::Repo | Anchor::Pattern(_) => None,
            Anchor::Entity(_) if watch == Some("none") => None,
            Anchor::Entity(e) => e.find(self.root, self.idx).definition.map(|d| (print_text(&d), None)),
            Anchor::Dir(d) => {
                if watch == Some("none") {
                    return None;
                }
                let mut files: Vec<String> =
                    self.idx.files.iter().map(|f| f.path.clone()).filter(|p| p.starts_with(&format!("{d}/"))).collect();
                files.sort();
                let mut rows = Vec::new();
                for f in files {
                    if let Some(t) = self.tsx(&f) {
                        rows.push(format!("{f}:{}", t.surface(None).fingerprint));
                    }
                }
                let joined: Vec<&str> = rows.iter().map(String::as_str).collect();
                Some((print_of(&joined), None))
            }
            Anchor::File(f) => {
                if watch == Some("none") {
                    return None;
                }
                let body = watch == Some("body");
                match self.tsx(f) {
                    Some(t) if !body => Some((t.surface(None), None)),
                    _ => self.text(f).map(|s| (print_text(&s), None)),
                }
            }
            Anchor::Symbol { path, qual, steps } => {
                let t = self.tsx(path)?;
                let s = t.sym(qual)?.clone();
                let n = t.node(&s)?;
                if !steps.is_empty() {
                    let b = select(n, steps)?;
                    let lines =
                        Lines { path: path.clone(), first: b.start_position().row + 1, last: b.end_position().row + 1 };
                    return Some((t.print(b, false), Some(lines)));
                }
                let surface = match watch {
                    Some("surface") => true,
                    Some(_) => false,
                    None => !matches!(
                        s.kind.as_str(),
                        "function" | "method" | "constructor" | "property" | "field" | "constant" | "variable"
                    ),
                };
                if watch == Some("none") {
                    return None;
                }
                let p = if surface { t.surface(Some(&s.name)) } else { t.print(n, true) };
                Some((p, Some(Lines { path: path.clone(), first: s.line, last: s.end_line })))
            }
        }
    }

    /// Where a function, class or block is in the file as it is now, by whole lines (decorators
    /// included), for an edit. None for the repository, a folder or a file.
    pub fn span(&mut self, anchor: &Anchor) -> Option<Span> {
        let Anchor::Symbol { path, qual, steps } = anchor else { return None };
        let t = self.tsx(path)?;
        let s = t.sym(qual)?.clone();
        let mut n = t.node(&s)?;
        if !steps.is_empty() {
            n = select(n, steps)?;
        }
        // An `export` wraps the declaration it exports.
        if let Some(p) = n.parent().filter(|p| p.kind() == "export_statement") {
            n = p;
        }
        let src = &t.src;
        let start = src[..n.start_byte()].rfind('\n').map_or(0, |i| i + 1);
        let end = src[n.end_byte()..].find('\n').map_or(src.len(), |i| n.end_byte() + i + 1);
        let indent: String = src[start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        Some(Span {
            path: path.clone(),
            start,
            end,
            line: n.start_position().row + 1,
            end_line: n.end_position().row + 1,
            indent,
            block: !steps.is_empty(),
            name: s.name.clone(),
            qual: s.qualified(),
            def_line: s.line,
            text: src.clone(),
        })
    }

    /// Where a note on this anchor applies, when that takes a look at the whole checkout.
    pub fn places(&mut self, anchor: &Anchor) -> Option<Places> {
        match anchor {
            Anchor::Pattern(p) => Some(p.matcher().map(|m| m.everywhere(self.root)).unwrap_or_default()),
            Anchor::Entity(e) => Some(e.find(self.root, self.idx).places(self.idx)),
            _ => None,
        }
    }

    /// The first and last line of a function or class.
    pub fn lines_of(&mut self, path: &str, qual: &str) -> Option<(usize, usize)> {
        self.tsx(path)?.sym(qual).map(|s| (s.line, s.end_line))
    }

    /// What identifies a symbol's code wherever it goes: its syntax without its own name,
    /// comments and docstrings; for a block, the block's.
    fn body_print(&mut self, path: &str, qual: &str) -> Option<(Print, usize, usize)> {
        let t = self.tsx(path)?;
        let s = t.sym(qual)?.clone();
        let n = t.node(&s)?;
        Some((t.print(n, true), s.line, s.end_line))
    }

    pub fn identity(&mut self, anchor: &Anchor, watch: Option<&str>) -> Option<Print> {
        match anchor {
            Anchor::Symbol { path, qual, steps } if steps.is_empty() => self.body_print(path, qual).map(|x| x.0),
            _ => self.print_now(anchor, watch).map(|x| x.0),
        }
    }

    pub fn resolve(&mut self, note: &Note) -> Resolved {
        let anchor = note.anchor();
        let watch = note.front.watch.as_deref();
        let mut r = Resolved {
            id: note.id.clone(),
            anchor: note.front.anchor.clone(),
            state: State::Current,
            moved_to: None,
            path: None,
            line: None,
            end_line: None,
            why: String::new(),
            places: None,
            print: None,
        };
        let unchanged = |p: &Print| note.front.fingerprint.as_deref().is_none_or(|f| f == p.fingerprint);
        match &anchor {
            Anchor::Repo => {
                r.why = "the repository".into();
            }
            Anchor::Dir(d) => {
                let here =
                    self.idx.files.iter().any(|f| f.path.starts_with(&format!("{d}/"))) || self.root.join(d).is_dir();
                let mut target = anchor.clone();
                if !here {
                    // Where most of its files went.
                    let mut votes: HashMap<String, usize> = HashMap::new();
                    for (a, b) in self.renamed(note.front.at.as_deref()) {
                        if let Some(rest) = a.strip_prefix(&format!("{d}/"))
                            && let Some(nd) = b.strip_suffix(&format!("/{rest}"))
                        {
                            *votes.entry(nd.to_string()).or_default() += 1;
                        }
                    }
                    match votes.into_iter().max_by_key(|(_, v)| *v) {
                        Some((nd, _)) => {
                            target = Anchor::Dir(nd);
                            r.moved_to = Some(target.render());
                        }
                        None => {
                            r.state = State::Orphaned;
                            r.why = "the folder is gone".into();
                            return r;
                        }
                    }
                }
                r.path = Some(target.render());
                let p = self.print_now(&target, watch);
                self.judge(&mut r, note, p.map(|x| x.0), &unchanged, "the public surface of the files in it changed");
            }
            Anchor::File(f) => {
                let mut target = f.clone();
                if !self.exists(f) {
                    match self.renamed(note.front.at.as_deref()).get(f) {
                        Some(n) => {
                            target = n.clone();
                            r.moved_to = Some(n.clone());
                        }
                        None => {
                            r.state = State::Orphaned;
                            r.why = "the file is gone".into();
                            return r;
                        }
                    }
                }
                r.path = Some(target.clone());
                let p = self.print_now(&Anchor::File(target), watch);
                self.judge(
                    &mut r,
                    note,
                    p.map(|x| x.0),
                    &unchanged,
                    if watch == Some("body") { "the file changed" } else { "its public surface changed" },
                );
            }
            Anchor::Symbol { path, qual, steps } => self.resolve_symbol(note, &mut r, path, qual, steps, watch),
            Anchor::Entity(e) => {
                let found = e.find(self.root, self.idx);
                let places = found.places(self.idx);
                if found.is_empty() {
                    r.state = State::Orphaned;
                    r.why = format!("the {} is gone", e.title());
                    return r;
                }
                let print = found.definition.as_deref().filter(|_| watch != Some("none")).map(print_text);
                self.judge(&mut r, note, print, &unchanged, "its definition changed");
                let first = found.at.iter().find(|a| a.defines).or(found.at.first());
                (r.path, r.line) = first.map(|a| (a.path.clone(), a.line.max(1))).unzip();
                r.places = Some(places);
            }
            Anchor::Pattern(_) => {
                let places = self.places(&anchor).unwrap_or_default();
                r.why = match places.total {
                    0 if note.front.kind == "rule" => "nothing matches now; it's told when something does".into(),
                    0 => "nothing matches it any more".into(),
                    _ => places.count(),
                };
                if places.total == 0 && note.front.kind != "rule" {
                    r.state = State::Orphaned;
                }
                (r.path, r.line) = places.at.first().map(|p| (p.path.clone(), p.line)).unzip();
                r.places = Some(places);
            }
        }
        r
    }

    fn judge(&self, r: &mut Resolved, note: &Note, p: Option<Print>, unchanged: &dyn Fn(&Print) -> bool, what: &str) {
        match p {
            Some(p) if !unchanged(&p) => {
                r.state = State::Changed;
                r.why = what.to_string();
                r.print = Some(p);
            }
            p => {
                r.print = p;
                if r.moved_to.is_some() {
                    r.state = State::Moved;
                    r.why = "followed git's rename".into();
                } else {
                    r.why = if note.front.fingerprint.is_some() {
                        "unchanged".into()
                    } else {
                        "no fingerprint to compare".into()
                    };
                }
            }
        }
    }

    fn resolve_symbol(
        &mut self,
        note: &Note,
        r: &mut Resolved,
        path: &str,
        qual: &str,
        steps: &[Step],
        watch: Option<&str>,
    ) {
        let fp = note.front.fingerprint.clone();
        let sk = note.front.sketch.clone();
        // 1. The file, or where git says it went.
        let mut file = path.to_string();
        if !self.exists(path)
            && let Some(n) = self.renamed(note.front.at.as_deref()).get(path)
        {
            file = n.clone();
        }
        let anchor_at = |f: &str, q: &str, st: &[Step]| Anchor::Symbol {
            path: f.to_string(),
            qual: q.to_string(),
            steps: st.to_vec(),
        };
        let set_moved = |r: &mut Resolved, a: Anchor| {
            let a = a.render();
            if a != note.front.anchor {
                r.moved_to = Some(a);
            }
        };
        let name = qual.rsplit('.').next().unwrap_or(qual).to_string();
        // 2. The symbol by name there.
        if self.tsx(&file).is_some_and(|t| t.sym(qual).is_some()) {
            let a = anchor_at(&file, qual, steps);
            if let Some((p, at)) = self.print_now(&a, watch) {
                if let Some(Lines { path, first, last }) = at {
                    (r.path, r.line, r.end_line) = (Some(path), Some(first), Some(last));
                }
                if fp.as_deref().is_none_or(|f| f == p.fingerprint) {
                    set_moved(r, a);
                    r.state = if r.moved_to.is_some() { State::Moved } else { State::Current };
                    r.why = if r.moved_to.is_some() { "followed git's rename".into() } else { "unchanged".into() };
                    r.print = Some(p);
                    return;
                }
                if !steps.is_empty() {
                    // A block: look for it elsewhere in the symbol before calling it changed.
                    if let Some((st, p2, l, e, exact)) =
                        self.find_block(&file, qual, steps, fp.as_deref(), sk.as_deref())
                    {
                        set_moved(r, anchor_at(&file, qual, &st));
                        (r.line, r.end_line) = (Some(l), Some(e));
                        r.state = if exact {
                            if r.moved_to.is_some() { State::Moved } else { State::Current }
                        } else {
                            State::Changed
                        };
                        r.why = if exact {
                            "the block moved inside the function".into()
                        } else {
                            "the block's code changed".into()
                        };
                        r.print = Some(p2);
                        return;
                    }
                }
                set_moved(r, a);
                r.state = State::Changed;
                r.why = if steps.is_empty() { "its code changed".into() } else { "the block's code changed".into() };
                r.print = Some(p);
                return;
            }
            if watch == Some("none") {
                set_moved(r, a);
                r.state = if r.moved_to.is_some() { State::Moved } else { State::Current };
                r.why = "not watched".into();
                return;
            }
            if !steps.is_empty() {
                if let Some((st, p2, l, e, exact)) = self.find_block(&file, qual, steps, fp.as_deref(), sk.as_deref()) {
                    set_moved(r, anchor_at(&file, qual, &st));
                    (r.path, r.line, r.end_line) = (Some(file.clone()), Some(l), Some(e));
                    r.state = if exact { State::Moved } else { State::Changed };
                    r.why = if exact {
                        "the block moved inside the function".into()
                    } else {
                        "the block's code changed".into()
                    };
                    r.print = Some(p2);
                    return;
                }
                // Taken out into a function of its own, unchanged.
                if let Some(f) = self.block_elsewhere(note, &file, qual, steps).filter(|f| f.exact) {
                    set_moved(r, anchor_at(&file, &f.qual, &f.steps));
                    (r.path, r.line, r.end_line) = (Some(file), Some(f.first), Some(f.last));
                    r.state = State::Moved;
                    r.why = format!("the block moved to `{}`, same code", f.qual);
                    r.print = Some(f.print);
                    return;
                }
                r.state = State::Orphaned;
                r.why = "the block is gone from the function".into();
                return;
            }
        }
        if !steps.is_empty() {
            // The function went elsewhere: one of that name still holding the block.
            let mut best: Option<(f32, Anchor, Print, usize, usize)> = None;
            let test = crate::impact::is_test_path(path);
            let container = qual.rsplit_once('.').map(|(c, _)| c.rsplit('.').next().unwrap_or(c).to_string());
            for i in self.idx.defined_named(&name) {
                let s = self.idx.sym(i);
                if (s.path == file && s.qualified() == qual)
                    || crate::impact::is_test_path(s.path) != test
                    || s.container != container.as_deref()
                {
                    continue;
                }
                let q = s.qualified();
                if let Some((st, p, l, e, exact)) = self.find_block(s.path, &q, steps, fp.as_deref(), sk.as_deref()) {
                    let sim = if exact { 1.0 } else { sk.as_deref().map(|k| similarity(k, &p.sketch)).unwrap_or(0.0) };
                    if best.as_ref().is_none_or(|b| sim > b.0) {
                        best = Some((sim, anchor_at(s.path, &q, &st), p, l, e));
                    }
                }
            }
            if let Some((sim, a, p, l, e)) = best {
                r.path = a.file().map(String::from);
                (r.line, r.end_line) = (Some(l), Some(e));
                set_moved(r, a);
                r.state = if sim >= 1.0 { State::Moved } else { State::Changed };
                r.why = if sim >= 1.0 {
                    "moved with its function, same code".into()
                } else {
                    "moved with its function, and edited".into()
                };
                r.print = Some(p);
                return;
            }
            // The function has another name now: in its file, whichever holds the block.
            if let Some(f) = self.block_elsewhere(note, &file, qual, steps) {
                set_moved(r, anchor_at(&file, &f.qual, &f.steps));
                (r.path, r.line, r.end_line) = (Some(file), Some(f.first), Some(f.last));
                r.state = if f.exact { State::Moved } else { State::Changed };
                let how = if f.exact { "same code" } else { "and edited" };
                r.why = format!("the block is in `{}` now, {how}", f.qual);
                r.print = Some(f.print);
                return;
            }
        }
        if !steps.is_empty() || fp.is_none() {
            r.state = State::Orphaned;
            r.why = "the symbol is gone".into();
            return;
        }
        let fp = fp.unwrap_or_default();
        let Some(sk) = sk else {
            r.state = State::Orphaned;
            r.why = "the symbol is gone".into();
            return;
        };
        // Moved and unchanged keeps its watched print; moved and edited needs a look.
        let land = |this: &mut Self, r: &mut Resolved, a: Anchor, l: usize, e: usize, why: String| {
            let p = this.print_now(&a, watch).map(|x| x.0);
            let same = p.as_ref().is_some_and(|p| p.fingerprint == fp);
            r.path = a.file().map(String::from);
            (r.line, r.end_line) = (Some(l), Some(e));
            set_moved(r, a);
            r.state = if same { State::Moved } else { State::Changed };
            r.why = if same { format!("{why}, unchanged") } else { format!("{why}, and its code changed") };
            r.print = p;
        };
        // 3. The same code under another name, in the same file: only when exactly one has it.
        let same_file: Vec<Symbol> = self.tsx(&file).map(|t| t.syms.clone()).unwrap_or_default();
        let mut exact = Vec::new();
        for s in &same_file {
            let q = s.qualified();
            if let Some((p, l, e)) = self.body_print(&file, &q)
                && p.sketch == sk
            {
                exact.push((q, l, e));
            }
        }
        if exact.len() == 1 {
            let (q, l, e) = exact.remove(0);
            let why = format!("renamed to `{q}`");
            land(self, r, anchor_at(&file, &q, &[]), l, e, why);
            return;
        }
        // 4. The same name elsewhere (a method: in a class of the same name), close enough to be
        // the same code moved, and maybe edited. Not into tests from code. A tie is no answer.
        let test = crate::impact::is_test_path(path);
        let (_, container) = Anchor::parse(&note.front.anchor)
            .symbol_name()
            .map(|(n, c)| (n.to_string(), c.map(String::from)))
            .unwrap_or_default();
        let mut scored: Vec<(f32, String, String, usize, usize)> = Vec::new();
        for i in self.idx.defined_named(&name) {
            let s = self.idx.sym(i);
            if (s.path == file && s.qualified() == qual)
                || crate::impact::is_test_path(s.path) != test
                || s.container != container.as_deref()
            {
                continue;
            }
            let q = s.qualified();
            let Some((p, l, e)) = self.body_print(s.path, &q) else { continue };
            scored.push((similarity(&sk, &p.sketch), s.path.to_string(), q, l, e));
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        if let Some((sim, f, q, l, e)) = scored.first().cloned() {
            let tie = scored.get(1).is_some_and(|x| x.0 == sim);
            if sim >= SIMILAR && !tie {
                let why = if sim >= 1.0 { "moved".to_string() } else { format!("moved ({:.0}% alike)", sim * 100.0) };
                land(self, r, anchor_at(&f, &q, &[]), l, e, why);
                return;
            }
        }
        r.state = State::Orphaned;
        r.why = "the symbol is gone".into();
    }

    /// A block of the anchor's kind in the symbol with the same code (or the closest, when close
    /// enough): (steps, print, lines, exact).
    fn find_block(
        &mut self,
        file: &str,
        qual: &str,
        steps: &[Step],
        fp: Option<&str>,
        sk: Option<&str>,
    ) -> Option<(Vec<Step>, Print, usize, usize, bool)> {
        let kind = steps.last()?.kind.clone();
        let t = self.tsx(file)?;
        let s = t.sym(qual)?.clone();
        let top = t.node(&s)?;
        let mut best: Option<(f32, Vec<Step>, Print, usize, usize)> = None;
        for b in blocks_in(top, None).into_iter().filter(|b| short(b.kind()) == kind) {
            let p = t.print(b, false);
            let sim = if fp == Some(p.fingerprint.as_str()) {
                1.0
            } else {
                sk.map(|k| similarity(k, &p.sketch)).unwrap_or(0.0)
            };
            if best.as_ref().is_none_or(|x| sim > x.0) {
                best = Some((sim, steps_to(top, b), p, b.start_position().row + 1, b.end_position().row + 1));
            }
        }
        best.filter(|b| b.0 >= SIMILAR).map(|(sim, st, p, l, e)| (st, p, l, e, sim >= 1.0))
    }

    /// The anchor for a line of a file: the innermost block at that line inside the innermost
    /// symbol, or the symbol itself, or the file.
    pub fn anchor_at_line(&mut self, path: &str, line: usize) -> Anchor {
        let Some(t) = self.tsx(path) else { return Anchor::File(path.to_string()) };
        let Some(s) = crate::index::enclosing(&t.syms, line).cloned() else { return Anchor::File(path.to_string()) };
        let Some(top) = t.node(&s) else { return Anchor::File(path.to_string()) };
        let lines: Vec<&str> = t.src.split('\n').collect();
        let txt = lines.get(line.saturating_sub(1)).copied().unwrap_or("");
        let col = txt.len() - txt.trim_start().len();
        let at = t
            .tree
            .root_node()
            .descendant_for_point_range(Point { row: line - 1, column: col }, Point { row: line - 1, column: col });
        let steps = match at {
            // A block counts only if it starts on that line or holds it.
            Some(n) => {
                let mut b = Some(n);
                while let Some(x) = b {
                    if x.id() == top.id() || is_block(&x) {
                        break;
                    }
                    b = x.parent();
                }
                match b {
                    Some(x) if x.id() != top.id() => steps_to(top, x),
                    _ => vec![],
                }
            }
            None => vec![],
        };
        Anchor::Symbol { path: path.to_string(), qual: s.qualified(), steps }
    }
}

/// Where an anchor's code is, by whole lines: bytes `start..end` of `text`, the file's content.
#[derive(Debug, Clone)]
pub struct Span {
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub end_line: usize,
    pub indent: String,
    /// A block inside a function, not the function itself.
    pub block: bool,
    pub name: String,
    pub qual: String,
    /// The line the symbol's name is on (its definition, for references).
    pub def_line: usize,
    pub text: String,
}

/// Lines `first` to `last` (from 1) of the file at `path`.
#[derive(Debug, Clone, PartialEq)]
pub struct Lines {
    pub path: String,
    pub first: usize,
    pub last: usize,
}
