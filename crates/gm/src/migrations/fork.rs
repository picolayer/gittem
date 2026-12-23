//! Two migrations after the same one, and what to change in the one that merges second.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::{Migration, Sql, Tool};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Fork {
    /// Alembic, Django, SQL, Flyway, …
    pub tool: &'static str,
    /// `parent`: both come after the same migration. `number`: both have the same number. `late`:
    /// the other has a later number or timestamp, and the tool won't go back for this one.
    pub kind: &'static str,
    /// The parent or number they share, or the later number.
    pub parent: String,
    /// The change's own migration, and the other one (paths).
    pub mine: String,
    pub theirs: String,
    /// What to change in `mine` once `theirs` is in, as an instruction.
    pub fix: String,
}

impl Fork {
    /// For whoever works on `mine`: what goes wrong and what to change. `other` names the work
    /// with `theirs`, or, when it's `merged`, the branch that has it.
    pub fn say(&self, other: &str, merged: bool) -> String {
        let Fork { tool, parent, mine, theirs, fix, .. } = self;
        let first = if merged {
            format!("Once your branch has it (`git rebase {}`)", other.trim_matches('`'))
        } else {
            "Whichever merges second changes its own; if it's yours".to_string()
        };
        let what = match self.kind {
            "late" => {
                return format!(
                    "{other} has the {tool} migration `{theirs}`, later than your `{mine}`: {tool} doesn't go back for one it has passed. {first}: {fix}."
                );
            }
            "number" => format!("the {tool} migration number {parent}"),
            _ => format!("{} {tool} migration after `{parent}`", if tool.starts_with('A') { "an" } else { "a" }),
        };
        let has = if merged { "already has" } else { "also adds" };
        let ends = if self.kind == "number" { "one number for two migrations" } else { "two heads" };
        format!(
            "{other} {has} {what}: `{theirs}`; yours is `{mine}`. Git merges both without a conflict and leaves {ends}, which fails when it's deployed. {first}: {fix}."
        )
    }
}

/// The forks a change's migrations make in one history of its base: a parent that has a child
/// there already, a number that is taken, a place in the order that has passed.
pub fn after_base(mine: &[&Migration], base: &[Migration]) -> Vec<Fork> {
    let have: HashSet<&str> = base.iter().map(|m| m.id.as_str()).collect();
    let there: Vec<&Migration> = base.iter().collect();
    match mine.first().map(|m| m.tool) {
        Some(Tool::Sql(kind)) => by_number(mine, &there, &there, kind),
        Some(_) => {
            let new: Vec<&Migration> = mine.iter().filter(|m| !have.contains(m.id.as_str())).copied().collect();
            // A history that has forks nobody joined lives with them.
            if new.is_empty() || Graph::of(&[&there]).open_fork() {
                return vec![];
            }
            by_parent(&new, &there, &Graph::of(&[&there, &new]))
        }
        None => vec![],
    }
}

/// The forks two changes make together, each as `a` sees it and as `b` does. What either already
/// makes with the base is left to [`after_base`]: they are compared again once that is fixed.
pub fn between(a: &[&Migration], b: &[&Migration], base: &[Migration]) -> Vec<(Fork, Fork)> {
    let (Some(first), Some(other)) = (a.first(), b.first()) else { return vec![] };
    if std::mem::discriminant(&first.tool) != std::mem::discriminant(&other.tool) {
        return vec![];
    }
    let there: Vec<&Migration> = base.iter().collect();
    let have: HashSet<&str> = base.iter().map(|m| m.id.as_str()).collect();
    // Each side's own: what both add is a stacked or cherry-picked change.
    let own = |x: &[&'_ Migration], y: &[&Migration]| -> Vec<usize> {
        let theirs: HashSet<(&str, &str)> = y.iter().map(|m| (m.id.as_str(), m.title.as_str())).collect();
        (0..x.len())
            .filter(|&i| !theirs.contains(&(x[i].id.as_str(), x[i].title.as_str())) && !have.contains(x[i].id.as_str()))
            .collect()
    };
    let mine: Vec<&Migration> = own(a, b).into_iter().map(|i| a[i]).collect();
    let theirs: Vec<&Migration> = own(b, a).into_iter().map(|i| b[i]).collect();
    if mine.is_empty() || theirs.is_empty() {
        return vec![];
    }
    let (ours, others) = match first.tool {
        Tool::Sql(kind) => {
            let same = |x: &[&Migration], y: &[&Migration]| {
                let all: Vec<&Migration> = there.iter().chain(y).copied().collect();
                by_number(x, y, &all, kind).into_iter().filter(|f| f.kind == "number").collect::<Vec<_>>()
            };
            (same(&mine, &theirs), same(&theirs, &mine))
        }
        _ => {
            let before = Graph::of(&[&there]);
            let all = Graph::of(&[&there, a, b]);
            // Shared parents only: one the base has no child of yet.
            let fresh = |new: &[&Migration]| -> Vec<usize> {
                (0..new.len())
                    .filter(|&i| all.parents(new[i]).iter().all(|p| !before.children.contains_key(p)))
                    .collect()
            };
            let mine: Vec<&Migration> = fresh(&mine).into_iter().map(|i| mine[i]).collect();
            let theirs: Vec<&Migration> = fresh(&theirs).into_iter().map(|i| theirs[i]).collect();
            (by_parent(&mine, &theirs, &all), by_parent(&theirs, &mine, &all))
        }
    };
    ours.into_iter()
        .filter_map(|f| {
            let back = others.iter().find(|o| o.parent == f.parent && o.kind == f.kind)?.clone();
            Some((f, back))
        })
        .collect()
}

/// One history as a graph: each migration's children.
struct Graph<'a> {
    all: HashMap<&'a str, &'a Migration>,
    children: HashMap<&'a str, Vec<&'a str>>,
    /// The app's label, for Django.
    label: Option<&'a str>,
}

impl<'a> Graph<'a> {
    fn of(parts: &[&[&'a Migration]]) -> Graph<'a> {
        let mut g = Graph { all: HashMap::new(), children: HashMap::new(), label: None };
        for m in parts.iter().flat_map(|p| p.iter()) {
            g.all.insert(&m.id, m);
        }
        g.label = Graph::label_of(&g.all);
        let mut edges: Vec<(&'a str, &'a str)> = Vec::new();
        for m in g.all.values() {
            // A squash stands beside what it replaces, not after it.
            if !m.replaces {
                edges.extend(g.parents(m).into_iter().map(|p| (p, m.id.as_str())));
            }
        }
        edges.sort_unstable();
        for (p, c) in edges {
            g.children.entry(p).or_default().push(c);
        }
        g
    }

    /// What `m` comes after in this history: another app's migration isn't a parent here.
    fn parents<'m>(&self, m: &'m Migration) -> Vec<&'m str> {
        m.after
            .iter()
            .filter(|(l, n)| m.tool != Tool::Django || self.label == Some(l.as_str()) && !n.starts_with("__"))
            .map(|(_, n)| n.as_str())
            .collect()
    }

    /// The label Django knows this folder's app by: its folder's name, a label that ends with it
    /// (`core` in `libcore`), else the one its migrations name each other with. Every app has an
    /// 0001_initial, so that one says nothing.
    fn label_of(all: &HashMap<&'a str, &'a Migration>) -> Option<&'a str> {
        let app = all.values().next()?.history.rsplit('/').nth(1).unwrap_or("").to_lowercase();
        let mut score: HashMap<&'a str, (u8, usize)> = HashMap::new();
        for (l, n) in all.values().flat_map(|m| &m.after) {
            let low = l.to_lowercase();
            let how = match () {
                _ if app.is_empty() => 0,
                _ if low == app => 3,
                _ if low.ends_with(&app) => 2,
                _ if n != "0001_initial" && all.contains_key(n.as_str()) => 1,
                _ => 0,
            };
            if how > 0 {
                let s = score.entry(l).or_insert((how, 0));
                *s = (s.0.max(how), s.1 + 1);
            }
        }
        score.into_iter().max_by_key(|(l, s)| (*s, *l)).map(|(l, _)| l)
    }

    /// `id` and everything after it.
    fn from(&self, id: &'a str) -> HashSet<&'a str> {
        let mut seen = HashSet::from([id]);
        let mut next = vec![id];
        while let Some(n) = next.pop() {
            for c in self.children.get(n).into_iter().flatten() {
                if seen.insert(c) {
                    next.push(c);
                }
            }
        }
        seen
    }

    /// Whether two migrations after one parent stay apart: neither is labelled as a branch, and
    /// nothing comes after both.
    fn apart(&self, x: &'a str, y: &'a str) -> bool {
        let labelled = |id: &str| self.all.get(id).is_some_and(|m| m.labelled);
        x != y && !labelled(x) && !labelled(y) && self.from(x).is_disjoint(&self.from(y))
    }

    fn open_fork(&self) -> bool {
        self.children.values().any(|c| c.iter().enumerate().any(|(i, x)| c[i + 1..].iter().any(|y| self.apart(x, y))))
    }

    /// The last migration from `id` on: where the next one goes.
    fn last(&self, id: &'a str, among: &HashSet<&str>) -> &'a str {
        let mut ends: Vec<&str> = self
            .from(id)
            .into_iter()
            .filter(|n| among.contains(n) && self.children.get(n).is_none_or(|c| !c.iter().any(|c| among.contains(c))))
            .collect();
        ends.sort_unstable();
        ends.last().copied().unwrap_or(id)
    }
}

fn by_parent<'a>(mine: &[&'a Migration], theirs: &[&'a Migration], g: &Graph<'a>) -> Vec<Fork> {
    let there: HashSet<&str> = theirs.iter().map(|m| m.id.as_str()).collect();
    let mut out: Vec<Fork> = Vec::new();
    for m in mine.iter().filter(|m| !m.replaces) {
        let found = g.parents(m).into_iter().find_map(|p| {
            let other = g.children.get(p)?.iter().find(|c| there.contains(*c) && g.apart(&m.id, c))?;
            Some((p, *other))
        });
        let Some((parent, other)) = found else { continue };
        let last = g.last(other, &there);
        out.push(Fork {
            tool: m.tool.name(),
            kind: "parent",
            parent: parent.to_string(),
            mine: m.path.clone(),
            theirs: g.all[other].path.clone(),
            fix: match m.tool {
                Tool::Django => django_fix(m, parent, last, g.label.unwrap_or_default()),
                _ if g.parents(m).len() > 1 => {
                    format!("in `{}`, replace `{parent}` with `{last}` in `down_revision`", m.path)
                }
                _ => format!("in `{}`, set `down_revision = \"{last}\"` (it is `\"{parent}\"`)", m.path),
            },
        });
    }
    out
}

fn django_fix(m: &Migration, parent: &str, last: &str, label: &str) -> String {
    let mut s = format!("in `{}`, depend on `(\"{label}\", \"{last}\")` instead of `{parent}`", m.path);
    let lead = |n: &str| n.split('_').next().and_then(|d| d.parse::<u64>().ok());
    if let (Some(n), Some(l)) = (&m.number, lead(last))
        && lead(&m.id).is_some_and(|mine| mine <= l)
    {
        let rest = m.id.strip_prefix(n.as_str()).unwrap_or("");
        s.push_str(&format!(", and rename it `{:0w$}{rest}.py`", l + 1, w = n.len()));
    }
    s
}

/// A number's place in the order.
fn place(id: &str) -> Vec<u128> {
    id.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// `theirs` is what `mine` is compared with, `taken` every number in use.
fn by_number(mine: &[&Migration], theirs: &[&Migration], taken: &[&Migration], tool: Sql) -> Vec<Fork> {
    let mut names: HashMap<&str, &str> = HashMap::new();
    for m in taken.iter().filter(|m| !theirs.iter().any(|t| t.path == m.path)).chain(theirs) {
        // Two migrations with one number already: here a number isn't an identity.
        if names.insert(&m.id, &m.title).is_some_and(|t| t != m.title) {
            return vec![];
        }
    }
    let Some(last) = taken.iter().max_by_key(|m| place(&m.id)) else { return vec![] };
    let paths: HashSet<&str> = taken.iter().map(|m| m.path.as_str()).collect();
    // golang-migrate is one library of several that read the same file names, and a short number
    // left free was usually kept for this.
    let ordered = matches!(tool, Sql::Flyway | Sql::Goose | Sql::Supabase)
        || tool == Sql::GolangMigrate && last.number.as_ref().is_some_and(|n| n.len() >= 10);
    let mut out: Vec<Fork> = Vec::new();
    let mut said: HashSet<&str> = HashSet::new();
    let mut sorted: Vec<&Migration> = mine.to_vec();
    sorted.sort_by_key(|m| (place(&m.id), m.path.clone()));
    for m in &sorted {
        if paths.contains(m.path.as_str()) || said.contains(m.id.as_str()) {
            continue;
        }
        let same = theirs.iter().find(|t| t.id == m.id);
        let (kind, other) = match same {
            Some(t) if t.title != m.title => ("number", *t),
            // The other direction of one that is there.
            Some(_) => continue,
            None if ordered && place(&m.id) < place(&last.id) => ("late", *last),
            None => continue,
        };
        said.insert(&m.id);
        // Those of the change that come before keep their order.
        let before = sorted.iter().map(|x| place(&x.id)).filter(|p| *p < place(&m.id)).collect::<HashSet<_>>().len();
        let both = sorted.iter().filter(|x| x.id == m.id).count() > 1;
        out.push(Fork {
            tool: m.tool.name(),
            kind,
            parent: other.number.clone().unwrap_or_else(|| other.id.clone()),
            mine: m.path.clone(),
            theirs: other.path.clone(),
            fix: rename(m, last, before, both, tool),
        });
    }
    out
}

fn rename(m: &Migration, last: &Migration, before: usize, both: bool, tool: Sql) -> String {
    let file = m.path.rsplit('/').next().unwrap_or(&m.path);
    if tool == Sql::Drizzle {
        return format!(
            "delete `{}`, its snapshot in `meta/` and its line in `meta/_journal.json`, then generate it again with drizzle-kit",
            m.path
        );
    }
    let (Some(old), Some(top)) = (&m.number, &last.number) else { return String::new() };
    let pair = if both { ", and its other direction with it" } else { "" };
    if top.len() >= 10 {
        return format!("rename `{}` with a timestamp after `{top}`{pair}", m.path);
    }
    let (head, tail) = match top.rfind(['.', '_']) {
        Some(i) => top.split_at(i + 1),
        None => ("", top.as_str()),
    };
    let next = tail.parse::<u64>().unwrap_or(0) + 1 + before as u64;
    let to = file.replacen(old.as_str(), &format!("{head}{next:0w$}", w = tail.len()), 1);
    format!("rename `{}` to `{to}`{pair}", m.path)
}
