//! Notes in the context engine: listing a checkout's notes and writing one, and the items that
//! put a note in front of an agent (on what it reads or edits, or on code that changed).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Hub, Item, NotesView, Project, Request, locate, relative};
use crate::index::CodeIndex;
use crate::notes::{Anchor, Entity, Found, Note, Relation, State};

/// A request about notes: which checkout (by `cwd`), and for a list, which path; for a new
/// note, its anchor and text.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NotesRequest {
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub anchor: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub watch: Option<String>,
    /// Say where the note would apply, and write nothing.
    #[serde(default)]
    pub dry_run: bool,
    /// Save a pattern that matches in a great many files.
    #[serde(default)]
    pub broad: bool,
}

pub(in crate::hub) fn notes_place(
    hub: &Hub,
    q: &NotesRequest,
) -> Result<(Arc<Project>, PathBuf, Arc<CodeIndex>), String> {
    let req = Request { cwd: q.cwd.clone(), project: q.project.clone(), ..Default::default() };
    let (p, root) = locate(hub, &req).ok_or("no project of this hub holds that folder")?;
    let idx = p.index().ok_or("the project isn't indexed yet")?;
    Ok((p, root, idx))
}

/// The notes of a checkout (all, or those for a path: on it, holding it, or inside it), each
/// with where it stands against the code.
pub fn notes_list(hub: &Hub, q: &NotesRequest) -> Result<Value, String> {
    let (_, root, idx) = notes_place(hub, q)?;
    let (notes, errors) = crate::notes::load(&root);
    let mut rs = crate::notes::Resolver::new(&root, &idx);
    rs.disk = true;
    let path = q
        .path
        .as_deref()
        .map(|p| relative(&root, p).unwrap_or_else(|| p.trim_start_matches("./").trim_end_matches('/').to_string()));
    let rows: Vec<Value> = notes
        .iter()
        .filter(|n| {
            let Some(p) = &path else { return true };
            n.anchor().scattered() || n.concerns(p)
        })
        .map(|n| (n, rs.resolve(n)))
        .filter(|(n, r)| path.as_ref().is_none_or(|p| r.concerns(n, p)))
        .map(|(n, r)| json!({ "note": n, "state": r }))
        .collect();
    Ok(json!({ "notes": rows, "errors": errors, "repeated": crate::notes::repeated(&notes) }))
}

/// A request for the check of a note: the note's id, and whether to write it down.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CheckRequest {
    pub id: String,
    #[serde(default)]
    pub write: bool,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
}

/// The check that would enforce a note on a pattern; written turned off when asked to.
pub fn notes_check(hub: &Hub, q: &CheckRequest) -> Result<Value, String> {
    let at = NotesRequest { cwd: q.cwd.clone(), project: q.project.clone(), ..Default::default() };
    let (_, root, idx) = notes_place(hub, &at)?;
    let (notes, _) = crate::notes::load(&root);
    let n = notes.iter().find(|n| n.id == q.id).ok_or_else(|| format!("no note `{}`", q.id))?;
    let places = crate::notes::Resolver::new(&root, &idx).places(&n.anchor()).unwrap_or_default();
    let p = crate::notes::propose(&root, n, &places, q.write).map_err(|e| e.to_string())?;
    Ok(json!(p))
}

/// Write a note in the checkout. An agent's starts as `proposed`.
pub fn notes_add(hub: &Hub, q: &NotesRequest, agent: Option<String>) -> Result<Value, String> {
    let (_, root, idx) = notes_place(hub, q)?;
    let mut rs = crate::notes::Resolver::new(&root, &idx);
    rs.disk = true;
    let written = q.anchor.as_deref().ok_or("`anchor` is required")?;
    let a = crate::notes::anchor_from(&mut rs, written).map_err(|e| e.to_string())?;
    let kind = q.kind.as_deref().unwrap_or("gotcha");
    let places = rs.places(&a);
    if q.dry_run {
        return Ok(json!({ "anchor": a.render(), "places": places }));
    }
    if let Some(p) = &places {
        crate::notes::worth(&a, kind, p, q.broad).map_err(|e| e.to_string())?;
    }
    let n = crate::notes::add(
        &mut rs,
        &a,
        kind,
        q.watch.as_deref(),
        q.text.as_deref().unwrap_or(""),
        agent.is_some(),
        agent,
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({ "note": n, "file": format!("{}/{}.md", crate::notes::DIR, n.id), "places": places }))
}

pub(super) fn note_item(n: &Note, reason: String) -> Item {
    let body: String = n.text.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = if body.chars().count() > 360 {
        format!("{}… (all of it in `{}/{}.md`)", body.chars().take(340).collect::<String>(), crate::notes::DIR, n.id)
    } else {
        body
    };
    let reason = if n.proposed() { format!("{reason}; proposed by an agent, not reviewed yet") } else { reason };
    Item {
        key: format!("note:{}", n.id),
        kind: "note",
        text: format!("A {} note on `{}`: {body}", n.front.kind, n.front.anchor),
        reason,
    }
}

/// What a checkout's notes on tables, routes and the like are about, as last found, by anchor.
pub(super) type Entities = Arc<HashMap<String, Found>>;

#[derive(Default)]
pub(super) struct EntitySlot {
    /// The index and the notes it was found with.
    of: (u64, u64),
    found: Option<Entities>,
    looking: bool,
}

impl super::Engine {
    /// Look for them in the background, when the index or the notes changed: it reads the whole
    /// index, and no hook waits for that. What was found before stands until then.
    pub(super) fn find_entities(&self, idx: &Arc<CodeIndex>, root: &Path) {
        let v = self.notes(idx, root);
        let all: Vec<Entity> = v
            .notes
            .iter()
            .flat_map(|n| n.places())
            .filter_map(|a| if let Anchor::Entity(e) = a { Some(e) } else { None })
            .collect();
        let of = (idx.indexed_at, crate::notes::stamp(root));
        let mut m = self.entities.lock().unwrap();
        if all.is_empty() {
            m.remove(root);
            return;
        }
        let slot = m.entry(root.to_path_buf()).or_default();
        if slot.looking || (slot.found.is_some() && slot.of == of) {
            return;
        }
        slot.looking = true;
        let (cache, idx, root) = (self.entities.clone(), idx.clone(), root.to_path_buf());
        std::thread::spawn(move || {
            let found: HashMap<String, Found> = all.iter().map(|e| (e.render(), e.find(&root, &idx))).collect();
            let mut m = cache.lock().unwrap();
            m.insert(root, EntitySlot { of, found: Some(Arc::new(found)), looking: false });
        });
    }

    fn entities(&self, root: &Path) -> Option<Entities> {
        self.entities.lock().unwrap().get(root)?.found.clone()
    }
}

/// The notes on what a file defines or uses: a table, a route, a package.
pub(super) fn entity_notes(
    hub: &Hub,
    v: &NotesView,
    root: &Path,
    rel: &str,
    touched: &[String],
    items: &mut Vec<Item>,
) {
    let Some(found) = hub.context.entities(root) else { return };
    for n in &v.notes {
        let why = n.places().into_iter().find_map(|a| match a {
            Anchor::Entity(e) => found.get(&e.render())?.why(&e, rel, touched),
            _ => None,
        });
        items.extend(why.map(|w| note_item(n, w)));
    }
}

/// The notes on patterns that match in a file: anywhere in it, or for an edit, in what it
/// touches (`touched`: none for a read, or when nothing says).
pub(super) fn pattern_notes(
    v: &NotesView,
    (idx, root): (&CodeIndex, &Path),
    rel: &str,
    touched: &[String],
    items: &mut Vec<Item>,
) {
    let (mut text, mut spans) = (None, None);
    for (n, m) in v.notes.iter().zip(&v.matchers).filter_map(|(n, m)| Some((n, m.as_ref()?))) {
        if !m.covers(rel) {
            continue;
        }
        // Read once, and only when some note is about files like it.
        let text = text.get_or_insert_with(|| crate::notes::read(root, rel));
        let Some(text) = text else { return };
        let mut at = m.lines(rel, text);
        if at.is_empty() {
            continue;
        }
        // Where the edited functions are in the file as it is now, not as it was indexed.
        let spans: &Vec<(usize, usize)> = spans.get_or_insert_with(|| {
            let mut rs = crate::notes::Resolver::new(root, idx);
            rs.disk = true;
            touched.iter().filter_map(|q| rs.lines_of(rel, q)).collect()
        });
        at.retain(|(a, b)| spans.is_empty() || spans.iter().any(|(c, d)| a <= d && c <= b));
        if at.is_empty() {
            continue;
        }
        let shown: Vec<String> = at.iter().take(4).map(|(l, _)| l.to_string()).collect();
        let more = if at.len() > 4 { format!(" and {} more", at.len() - 4) } else { String::new() };
        let line = if at.len() == 1 { "line" } else { "lines" };
        items.push(note_item(n, format!("this file has it: {line} {}{more}", shown.join(", "))));
    }
}

/// The notes for a file, most specific first: on what's being edited (or, for a read, anything
/// in the file), on the file, on the folders holding it, then on code it uses.
pub(super) fn note_items(v: &NotesView, rel: &str, touched: &[String], items: &mut Vec<Item>) {
    let mut found: Vec<((u8, usize, bool), Item)> = Vec::new();
    for (i, n) in v.notes.iter().enumerate() {
        let rank_at = |at: usize, a: &Anchor| match a.relation(rel) {
            Some(Relation::Inside) => {
                let Anchor::Symbol { qual, steps, .. } = a else { return None };
                let what = if steps.is_empty() { format!("`{qual}`") } else { format!("a block in `{qual}`") };
                if touched.is_empty() {
                    Some((0, 0, format!("on {what}, in this file")))
                } else if touched
                    .iter()
                    .any(|t| t == qual || t.starts_with(&format!("{qual}.")) || qual.starts_with(&format!("{t}.")))
                {
                    Some((0, 0, format!("on {what}, which you're editing")))
                } else {
                    None
                }
            }
            Some(Relation::Is) => Some((1, 0, "on this file".to_string())),
            Some(Relation::Holds(0)) => Some((3, 0, "on the whole repository".to_string())),
            Some(Relation::Holds(d)) => {
                Some((2, 100 - d.min(99), format!("on `{}`, which holds this file", a.render())))
            }
            None if at > 0 => None,
            None => {
                let uses = v.users.get(i).is_some_and(|us| {
                    us.iter().any(|(f, s)| {
                        // `s` names every symbol around the use (`factory._parse`); `t` is the
                        // symbol edited, qualified by its class only.
                        f == rel
                            && (touched.is_empty()
                                || s.as_ref()
                                    .is_some_and(|s| touched.iter().any(|t| s == t || s.ends_with(&format!(".{t}")))))
                    })
                });
                let (Some(f), Some((name, _))) = (a.file(), a.symbol_name()) else { return None };
                uses.then(|| (4, 0, format!("on `{name}` in `{f}`, which this code uses")))
            }
        };
        let places = n.places();
        let rank = places.iter().enumerate().filter_map(|(at, a)| rank_at(at, a)).min();
        if let Some((g, o, reason)) = rank {
            found.push(((g, o, n.proposed()), note_item(n, reason)));
        }
    }
    found.sort_by_key(|(k, _)| *k);
    items.extend(found.into_iter().map(|(_, i)| i));
}

/// Notes on code that changed: resolved against the checkout's files on disk.
pub(super) fn stale_notes(
    idx: &CodeIndex,
    root: &Path,
    v: &NotesView,
    files: &[String],
    quals: Option<&[String]>,
) -> Vec<(Note, crate::notes::Resolved)> {
    let mut rs = crate::notes::Resolver::new(root, idx);
    for f in files {
        if let Ok(t) = std::fs::read_to_string(root.join(f)) {
            rs.overrides.insert(f.clone(), t);
        }
    }
    let mut out = Vec::new();
    for n in &v.notes {
        let a = n.anchor();
        let Some(f) = a.file() else { continue };
        if !files.iter().any(|x| x == f) {
            continue;
        }
        if let (Some(qs), Anchor::Symbol { qual, .. }) = (quals, &a)
            && !qs.iter().any(|t| t == qual || t.starts_with(&format!("{qual}.")) || qual.starts_with(&format!("{t}.")))
        {
            continue;
        }
        let r = rs.resolve(n);
        if r.state != State::Current {
            out.push((n.clone(), r));
        }
    }
    out
}

pub(super) fn stale_item(n: &Note, r: &crate::notes::Resolved) -> Item {
    let file = format!("{}/{}.md", crate::notes::DIR, n.id);
    let (text, reason) = match r.state {
        State::Changed => (
            format!(
                "The {} note on `{}` describes code that changed ({}): \"{}\" Check it still holds, then `gm notes verify {}`; if it doesn't, change `{file}`",
                n.front.kind,
                n.front.anchor,
                r.why,
                n.title(),
                n.id
            ),
            "notes are kept true with the code they describe",
        ),
        State::Orphaned => (
            format!(
                "The code the {} note on `{}` describes is gone ({}): move its anchor or delete `{file}`",
                n.front.kind, n.front.anchor, r.why
            ),
            "a note on code that's gone misleads the next reader",
        ),
        _ => (
            format!(
                "The note on `{}` follows its code to `{}` ({}): `gm notes check --fix` updates its anchor",
                n.front.anchor,
                r.moved_to.as_deref().unwrap_or("?"),
                r.why
            ),
            "so the note keeps reaching whoever works on that code",
        ),
    };
    Item { key: format!("note-state:{}:{:?}", n.id, r.state), kind: "note", text, reason: reason.into() }
}

#[cfg(test)]
mod tests {
    use super::super::{Touched, answer};
    use super::*;

    #[test]
    fn a_note_on_a_pattern_reaches_every_place_it_matches() {
        let t = std::env::temp_dir().join(format!("gm-pattern-notes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("src")).unwrap();
        let loans = "def due(x):\n    return datetime.now() + x\n\n\ndef name(x):\n    return x.name\n";
        std::fs::write(t.join("src/loans.py"), loans).unwrap();
        std::fs::write(t.join("src/books.py"), "def price(b):\n    return b.cost\n").unwrap();
        crate::git::run(&t, &["init", "-q", "-b", "main"]).unwrap();
        let hub = Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(t.to_str().unwrap(), None, true).unwrap();
        hub.reindex_project(&p).unwrap();
        let q = |anchor: &str, kind: &str, dry_run: bool| NotesRequest {
            cwd: Some(t.to_string_lossy().into()),
            anchor: Some(anchor.into()),
            text: Some("Use `utc_now()`.".into()),
            kind: Some(kind.into()),
            dry_run,
            ..Default::default()
        };
        let v = notes_add(&hub, &q("datetime.now() in src/**", "gotcha", true), None).unwrap();
        assert_eq!((&v["places"]["total"], &v["places"]["at"][0]["line"]), (&json!(1), &json!(2)));
        assert!(!t.join(crate::notes::DIR).exists(), "a preview writes nothing");
        assert!(
            notes_add(&hub, &q("code: time.time()", "gotcha", false), None).unwrap_err().contains("nothing matches")
        );
        notes_add(&hub, &q("code: time.time()", "rule", false), None).unwrap();
        notes_add(&hub, &q("datetime.now() in src/**", "gotcha", false), None).unwrap();

        let ask = |s: &str, moment: &str, file: &str, symbol: Option<&str>| {
            let req = Request {
                moment: moment.into(),
                session: Some(s.into()),
                cwd: Some(t.to_string_lossy().into()),
                path: Some(t.join(file).to_string_lossy().into()),
                symbols: symbol.map(|n| Touched { name: n.into(), container: None }).into_iter().collect(),
                ..Default::default()
            };
            answer(&hub, &req).text
        };
        let said = ask("a", "read", "src/loans.py", None);
        assert!(said.contains("code: datetime.now() in src/**") && said.contains("line 2"), "{said}");
        assert!(!ask("a", "edit", "src/loans.py", Some("due")).contains("utc_now"), "once a session");
        assert!(!ask("b", "edit", "src/loans.py", Some("name")).contains("utc_now"), "not what it edits");
        assert!(ask("b", "edit", "src/loans.py", Some("due")).contains("utc_now"));
        // Nothing in books.py, until an edit writes it.
        assert!(!ask("c", "read", "src/books.py", None).contains("utc_now"));
        std::fs::write(t.join("src/books.py"), "def price(b):\n    return b.cost(time.time())\n").unwrap();
        assert!(ask("c", "edited", "src/books.py", Some("price")).contains("code: time.time()"));

        let list = |path: &str| {
            let q = NotesRequest { path: Some(path.into()), ..q("", "", false) };
            notes_list(&hub, &q).unwrap()["notes"].as_array().unwrap().len()
        };
        assert_eq!((list("src/loans.py"), list("src/books.py"), list("src")), (1, 1, 2));
        std::fs::remove_dir_all(&t).unwrap();
    }
}
