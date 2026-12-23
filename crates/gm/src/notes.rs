//! Notes anchored anywhere in the code tree ([spec §20.1](../../docs/spec/14-context-engine.md)):
//! `.gittem/notes/*.md`, each a decision, rule, gotcha, concept, question or lesson about the
//! repository, a folder, a file, a symbol, or a block inside a symbol.
//!
//! A note keeps a fingerprint of what it describes: the tokens of the code, without comments,
//! docstrings, whitespace or the symbol's own name. When the code changes, each note is
//! **current** (same fingerprint), **moved** (found elsewhere: git's renames, the same name in
//! another file with close enough code, or the same code under another name), **changed** (what it
//! describes changed: someone should check the note still holds) or **orphaned** (gone).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tree_sitter::{Node, Parser};

use crate::index::Lang;

mod check;
mod cli;
mod entity;
mod import;
mod incidents;
mod pattern;
mod print;
mod resolve;

pub use check::propose;
pub use cli::{Cmd, run};
pub use entity::{Entity, Found};
pub use incidents::repeated;
use pattern::BROAD;
pub use pattern::{How, Matcher, Pattern, Places, read};
pub use resolve::{Lines, Resolved, Resolver, Span, State};

pub const DIR: &str = ".gittem/notes";
pub const KINDS: &[&str] = &["decision", "rule", "gotcha", "concept", "question", "lesson"];

// ------------------------------------------------------------------ notes on disk

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Front {
    pub anchor: String,
    /// Other files and symbols it is about: shown there too, not watched for changes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    #[serde(default = "default_kind")]
    pub kind: String,
    /// `proposed` (written by an agent, not reviewed) or `accepted` (the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// `body`, `surface` or `none`; by default a function's body, and the public surface of a
    /// class, file or folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketch: Option<String>,
    /// The commit the anchor was last checked at: where git's renames are counted from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    /// Where it was imported from (`sgx:.sgx/notes/x.md`): importing again skips it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

fn default_kind() -> String {
    "gotcha".into()
}

#[derive(Debug, Clone, Serialize)]
pub struct Note {
    pub id: String,
    #[serde(flatten)]
    pub front: Front,
    pub text: String,
}

impl Note {
    pub fn title(&self) -> String {
        let t =
            self.text.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or("");
        t.to_string()
    }
    pub fn proposed(&self) -> bool {
        self.front.status.as_deref() == Some("proposed")
    }
    pub fn anchor(&self) -> Anchor {
        Anchor::parse(&self.front.anchor)
    }
    /// Everywhere it is shown: its anchor, then the other places it is about.
    pub fn places(&self) -> Vec<Anchor> {
        std::iter::once(self.anchor()).chain(self.front.also.iter().map(|a| Anchor::parse(a))).collect()
    }
    /// Whether it belongs in the notes for a file or folder: on it, holding it or inside it.
    pub fn concerns(&self, path: &str) -> bool {
        self.places().iter().any(|a| {
            a.relation(path).is_some()
                || a.render().trim_end_matches('/').starts_with(&format!("{path}/"))
                || matches!(a, Anchor::Dir(d) if d == path)
        })
    }
}

pub fn parse_note(id: &str, text: &str) -> Result<Note> {
    let rest = text.trim_start().strip_prefix("---").context("a note starts with `---` and its front matter")?;
    let (front, after) = rest.split_once("\n---").context("front matter isn't closed with `---`")?;
    let front: Front = serde_yaml_ng::from_str(front).with_context(|| format!("{id}: front matter"))?;
    if front.anchor.trim().is_empty() {
        bail!("{id}: no `anchor`");
    }
    if !KINDS.contains(&front.kind.as_str()) {
        bail!("{id}: kind `{}` is not one of {}", front.kind, KINDS.join(", "));
    }
    Ok(Note { id: id.to_string(), front, text: after.trim_start_matches('-').trim().to_string() })
}

pub fn render_note(n: &Note) -> String {
    let front = serde_yaml_ng::to_string(&n.front).unwrap_or_default();
    format!("---\n{}---\n{}\n", front, n.text.trim())
}

/// The notes in `.gittem/notes/`, by id; unreadable ones are reported, not skipped silently.
pub fn load(root: &Path) -> (Vec<Note>, Vec<String>) {
    let (mut notes, mut errors) = (Vec::new(), Vec::new());
    let Ok(rd) = std::fs::read_dir(root.join(DIR)) else { return (notes, errors) };
    let mut files: Vec<PathBuf> =
        rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "md")).collect();
    files.sort();
    for f in files {
        let id = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::read_to_string(&f).map_err(anyhow::Error::from).and_then(|t| parse_note(&id, &t)) {
            Ok(n) => notes.push(n),
            Err(e) => errors.push(format!("{DIR}/{id}.md: {e:#}")),
        }
    }
    (notes, errors)
}

/// A stamp that changes when any note file changes: their count, names, sizes and times.
pub fn stamp(root: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(root.join(DIR)) else { return 0 };
    let mut h = blake3::Hasher::new();
    let mut rows: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
            Some(format!("{}:{}:{t}", e.file_name().to_string_lossy(), m.len()))
        })
        .collect();
    rows.sort();
    for r in rows {
        h.update(r.as_bytes());
    }
    u64::from_le_bytes(h.finalize().as_bytes()[..8].try_into().unwrap())
}

// ------------------------------------------------------------------ anchors

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub kind: String,
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anchor {
    Repo,
    Dir(String),
    File(String),
    /// `path#Container.name`, then optionally `> for[0] > if[1]`: a block inside it.
    Symbol {
        path: String,
        qual: String,
        steps: Vec<Step>,
    },
    /// `code: datetime.now() in src/app/**`: every place it matches.
    Pattern(Pattern),
    /// `table:orders`, `route:POST /api/loans`: something no one file is.
    Entity(Entity),
}

fn clean(p: &str) -> String {
    p.trim().trim_start_matches("./").to_string()
}

impl Anchor {
    pub fn parse(s: &str) -> Anchor {
        let s = s.trim();
        if s.is_empty() || s == "." || s == "./" {
            return Anchor::Repo;
        }
        if let Some(p) = Pattern::parse(s) {
            return Anchor::Pattern(p);
        }
        if let Some(e) = Entity::parse(s) {
            return Anchor::Entity(e);
        }
        if let Some((p, rest)) = s.split_once('#') {
            let mut parts = rest.split('>').map(str::trim);
            let qual = parts.next().unwrap_or("").to_string();
            let steps = parts
                .filter_map(|p| {
                    let (k, i) = p.split_once('[')?;
                    Some(Step { kind: k.trim().to_string(), index: i.trim().trim_end_matches(']').parse().ok()? })
                })
                .collect();
            return Anchor::Symbol { path: clean(p), qual, steps };
        }
        if s.ends_with('/') {
            return Anchor::Dir(clean(s).trim_end_matches('/').to_string());
        }
        Anchor::File(clean(s))
    }

    pub fn render(&self) -> String {
        match self {
            Anchor::Repo => ".".into(),
            Anchor::Dir(d) => format!("{d}/"),
            Anchor::File(f) => f.clone(),
            Anchor::Symbol { path, qual, steps } => {
                let mut s = format!("{path}#{qual}");
                for st in steps {
                    s.push_str(&format!(" > {}[{}]", st.kind, st.index));
                }
                s
            }
            Anchor::Pattern(p) => p.render(),
            Anchor::Entity(e) => e.render(),
        }
    }

    /// The file it's in, for a file or symbol.
    pub fn file(&self) -> Option<&str> {
        match self {
            Anchor::File(f) | Anchor::Symbol { path: f, .. } => Some(f),
            _ => None,
        }
    }

    /// Whether where it is takes a look at the whole checkout.
    pub fn scattered(&self) -> bool {
        matches!(self, Anchor::Pattern(_) | Anchor::Entity(_))
    }

    /// How a note here relates to the file `path`: it holds it (repository, folders), is it, or
    /// is inside it (a symbol or block).
    pub fn relation(&self, path: &str) -> Option<Relation> {
        match self {
            Anchor::Repo => Some(Relation::Holds(0)),
            Anchor::Dir(d) => path.starts_with(&format!("{d}/")).then(|| Relation::Holds(d.matches('/').count() + 1)),
            Anchor::File(f) => (f == path).then_some(Relation::Is),
            Anchor::Symbol { path: f, .. } => (f == path).then_some(Relation::Inside),
            // Where it matches takes the file's text: see `Matcher`.
            Anchor::Pattern(_) | Anchor::Entity(_) => None,
        }
    }

    /// `Container.name` → (name, container).
    pub fn symbol_name(&self) -> Option<(&str, Option<&str>)> {
        let Anchor::Symbol { qual, .. } = self else { return None };
        Some(match qual.rsplit_once('.') {
            Some((c, n)) => (n, Some(c.rsplit('.').next().unwrap_or(c))),
            None => (qual.as_str(), None),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Relation {
    /// The repository or a folder holding the file, with the folder's depth.
    Holds(usize),
    Is,
    Inside,
}

// ------------------------------------------------------------------ writing notes

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    out.trim_end_matches('-').to_string()
}

pub fn head(root: &Path) -> Option<String> {
    let o = crate::git::read_command(root).args(["rev-parse", "HEAD"]).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Turn what someone typed into an anchor: `path:LINE` (a block or symbol at that line),
/// `path#Symbol`, a file, a folder, `.`, a pattern (`code: …`, or `… in GLOB`), or something the
/// system is made of (`table:orders`).
pub fn anchor_from(rs: &mut Resolver, written: &str) -> Result<Anchor> {
    let w = written.trim();
    let bare = || Some(Pattern::of(How::Code, w)).filter(|p| p.within.is_some() && !rs.exists(w));
    if let Some(p) = Pattern::parse(w).or_else(bare) {
        p.matcher()?;
        return Ok(Anchor::Pattern(p));
    }
    if let Some(e) = Entity::parse(w) {
        if e.find(rs.root, rs.idx).is_empty() {
            let like = e.like(rs.root, rs.idx);
            let like = like.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
            bail!("no {} here{}", e.title(), if like.is_empty() { like } else { format!(". Close to it: {like}") });
        }
        return Ok(Anchor::Entity(e));
    }
    if let Some((p, l)) = w.rsplit_once(':')
        && let Ok(line) = l.parse::<usize>()
    {
        let p = clean(p);
        if !rs.exists(&p) {
            bail!("no file `{p}`");
        }
        return Ok(rs.anchor_at_line(&p, line));
    }
    let a = Anchor::parse(w);
    match &a {
        Anchor::File(f) if rs.root.join(f).is_dir() => Ok(Anchor::Dir(f.trim_end_matches('/').to_string())),
        Anchor::File(f) if !rs.exists(f) => bail!("no file `{f}`"),
        Anchor::Dir(d) if !rs.root.join(d).is_dir() => bail!("no folder `{d}`"),
        Anchor::Symbol { path, qual, .. } => {
            if !rs.exists(path) {
                bail!("no file `{path}`");
            }
            let t = rs.tsx(path).with_context(|| format!("can't parse `{path}`"))?;
            if t.sym(qual).is_none() {
                bail!("no `{qual}` in `{path}`");
            }
            Ok(a)
        }
        _ => Ok(a),
    }
}

/// Whether a note may be saved where it applies: a pattern that matches nothing says nothing
/// about the code (a rule does, about what comes), and one that matches everywhere little.
pub fn worth(anchor: &Anchor, kind: &str, places: &Places, broad: bool) -> Result<()> {
    if places.total == 0 && kind != "rule" {
        bail!(
            "nothing matches `{}` in this checkout (a note of kind `rule` may still say it, for new code)",
            anchor.render()
        );
    }
    if places.files > BROAD && !broad && matches!(anchor, Anchor::Pattern(_)) {
        bail!(
            "`{}` matches {}: narrow it (` in src/api/**`), or say it's meant with `broad`",
            anchor.render(),
            places.count()
        );
    }
    Ok(())
}

/// Write a new note; returns its id.
pub fn add(
    rs: &mut Resolver,
    anchor: &Anchor,
    kind: &str,
    watch: Option<&str>,
    text: &str,
    proposed: bool,
    author: Option<String>,
) -> Result<Note> {
    if !KINDS.contains(&kind) {
        bail!("kind `{kind}` is not one of {}", KINDS.join(", "));
    }
    if text.trim().is_empty() {
        bail!("a note needs text");
    }
    let print = rs.print_now(anchor, watch).map(|p| p.0);
    let ident = rs.identity(anchor, watch);
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("note");
    let place = match anchor {
        Anchor::Repo => "repo",
        Anchor::Dir(d) => d.rsplit('/').next().unwrap_or(d),
        Anchor::Pattern(p) => p.pattern.as_str(),
        Anchor::Entity(e) => e.name.as_str(),
        _ => {
            anchor.symbol_name().map(|(n, _)| n).or(anchor.file().and_then(|f| f.rsplit('/').next())).unwrap_or("note")
        }
    };
    let base = slug(&format!("{place} {first}"));
    let dir = rs.root.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let mut id = base.clone();
    let mut i = 2;
    while dir.join(format!("{id}.md")).exists() {
        id = format!("{base}-{i}");
        i += 1;
    }
    let note = Note {
        id: id.clone(),
        front: Front {
            anchor: anchor.render(),
            also: vec![],
            kind: kind.to_string(),
            status: proposed.then(|| "proposed".to_string()),
            watch: watch.map(String::from),
            fingerprint: print.as_ref().map(|p| p.fingerprint.clone()),
            sketch: ident.as_ref().map(|p| p.sketch.clone()),
            at: head(rs.root),
            author,
            created: Some(crate::changelog::today()),
            from: None,
        },
        text: text.trim().to_string(),
    };
    std::fs::write(dir.join(format!("{id}.md")), render_note(&note))?;
    Ok(note)
}

/// Record that a note still holds for the code as it is now, at its new place if it moved.
pub fn verify(rs: &mut Resolver, note: &Note, accept: bool) -> Result<Note> {
    let r = rs.resolve(note);
    if r.state == State::Orphaned {
        bail!("{}: the code it describes is gone ({}); move the note's anchor or delete the note", note.id, r.why);
    }
    let mut n = note.clone();
    if let Some(m) = &r.moved_to {
        n.front.anchor = m.clone();
    }
    let p = rs.print_now(&n.anchor(), n.front.watch.as_deref()).map(|p| p.0);
    let ident = rs.identity(&n.anchor(), n.front.watch.as_deref());
    n.front.fingerprint = p.as_ref().map(|p| p.fingerprint.clone());
    n.front.sketch = ident.as_ref().map(|p| p.sketch.clone());
    n.front.at = head(rs.root);
    if accept {
        n.front.status = None;
    }
    std::fs::write(rs.root.join(DIR).join(format!("{}.md", n.id)), render_note(&n))?;
    Ok(n)
}

/// Follow notes whose code moved: rewrite their anchors. Notes whose code changed keep their
/// fingerprint until someone verifies them.
pub fn follow(rs: &mut Resolver, notes: &[Note]) -> Result<Vec<(String, String, String)>> {
    let mut out = Vec::new();
    for n in notes {
        let r = rs.resolve(n);
        if let (Some(to), State::Moved) = (&r.moved_to, r.state) {
            let mut m = n.clone();
            m.front.anchor = to.clone();
            m.front.at = head(rs.root);
            std::fs::write(rs.root.join(DIR).join(format!("{}.md", m.id)), render_note(&m))?;
            out.push((n.id.clone(), n.front.anchor.clone(), to.clone()));
        }
    }
    Ok(out)
}

/// Whether `src` parses without errors as `lang`, else the first error's line and text.
pub fn syntax_error(lang: Lang, src: &str) -> Option<(usize, String)> {
    let mut p = Parser::new();
    p.set_language(&lang.language()).ok()?;
    let tree = p.parse(src, None)?;
    let root = tree.root_node();
    if !root.has_error() {
        return None;
    }
    let mut cur = root.walk();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.is_error() || n.is_missing() {
            let line = n.start_position().row + 1;
            let text = src.lines().nth(line - 1).unwrap_or("").trim().to_string();
            return Some((line, if n.is_missing() { format!("missing `{}` near: {text}", n.kind()) } else { text }));
        }
        let kids: Vec<Node> = n.children(&mut cur).filter(|c| c.has_error() || c.is_missing()).collect();
        stack.extend(kids.into_iter().rev());
    }
    Some((root.start_position().row + 1, String::new()))
}

#[cfg(test)]
mod tests;
