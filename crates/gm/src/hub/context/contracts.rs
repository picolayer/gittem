//! After an edit of a contract file, or of a file that serves routes: what it breaks for others,
//! who that is, and how to make the change without breaking them.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use super::{Item, count};
use crate::breaking::{self, check};
use crate::git;

/// By (commit, file): whether the file held a contract there. A commit doesn't change.
type Kept = HashMap<(String, String), bool>;

fn held(root: &Path, commit: &str, rel: &str) -> bool {
    static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
    if !breaking::may_hold(rel) {
        return false;
    }
    let key = (commit.to_string(), rel.to_string());
    if let Some(h) = KEPT.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return *h;
    }
    let text = git::read(root, &["show", &format!("{commit}:{rel}")]);
    let h = text.is_some_and(|t| breaking::holds(rel, &t));
    let mut g = KEPT.lock().unwrap();
    let kept = g.get_or_insert_with(HashMap::new);
    if kept.len() > 5000 {
        kept.clear();
    }
    kept.insert(key, h);
    h
}

pub(super) fn broken(root: &Path, files: &[String], items: &mut Vec<Item>) {
    let Some(base) = super::removed::start(root) else { return };
    let mine: Vec<String> = files.iter().filter(|f| held(root, &base, f)).take(5).cloned().collect();
    if mine.is_empty() {
        return;
    }
    // These files alone first: most edits of a contract break nothing.
    let sides = breaking::Sides { root, from: &base, to: None };
    if breaking::compare(&sides, &mine, true).changes.is_empty() {
        return;
    }
    // Then the whole change: what left one file may be in another.
    let info = crate::checks::BaseInfo { git: true, base_sha: Some(base.clone()), ..Default::default() };
    let changed = crate::checks::changed_files(root, &info).unwrap_or_default();
    let own = crate::checks::load(root).checks.into_iter().find(|c| c.kind == crate::checks::Kind::ContractBreaks);
    if own.as_ref().is_some_and(|c| !c.enabled) {
        return;
    }
    let changed: Vec<String> = changed.into_iter().filter(|p| own.as_ref().is_none_or(|c| c.applies_to(p))).collect();
    let found = breaking::changes(root, &base, &changed, true);
    let here = |c: &breaking::Change| mine.contains(&c.path) || c.also.iter().any(|p| mine.contains(p));
    let open: Vec<String> = found.changes.iter().filter(|c| c.open() && here(c)).map(check::message).collect();
    if open.is_empty() {
        return;
    }
    let more = if open.len() > 3 { format!("; and {} more in `check_changes`", open.len() - 3) } else { String::new() };
    items.push(Item {
        key: format!("contracts:{}", mine.join(",")),
        kind: "contract",
        text: format!(
            "{} in `{}`: {}{more}",
            count(open.len(), "contract break"),
            mine.join("`, `"),
            open[..open.len().min(3)].join("; ")
        ),
        reason: check::MEANT.into(),
    });
}
