//! After an edit removes or renames a definition (AS13): who still uses it where this checkout
//! can't show it. Other worktrees and open pull requests that start using it, and the target
//! branch's new uses since the checkout branched, would break when both merge.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{Hub, Item, Project};
use crate::git;
use crate::index::CodeIndex;

/// Per checkout: when its merge base was read, and the merge base.
type Starts = HashMap<PathBuf, (Instant, Option<String>)>;

/// Where the checkout's branch started: its merge base with the default branch, for 30 s.
pub(super) fn start(root: &Path) -> Option<String> {
    static SEEN: Mutex<Option<Starts>> = Mutex::new(None);
    if let Some((at, mb)) = SEEN.lock().unwrap().get_or_insert_with(HashMap::new).get(root)
        && at.elapsed() < Duration::from_secs(30)
    {
        return mb.clone();
    }
    let mb = crate::branches::default_ref(root).and_then(|b| git::read_trimmed(root, &["merge-base", "HEAD", &b.name]));
    SEEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(root.to_path_buf(), (Instant::now(), mb.clone()));
    mb
}

/// The names a file's lines define, as the conflict report reads them.
fn names(rel: &str, content: &str) -> HashSet<String> {
    use crate::hub::conflicts::breaks::{defines_in, top_level};
    let mut block = "";
    let mut out = HashSet::new();
    for l in content.lines() {
        if let Some(n) = defines_in(rel, l, block) {
            out.insert(n.to_string());
        }
        if top_level(l) {
            block = l;
        }
    }
    out
}

/// By (commit, file): the names the file defines there.
type Kept = HashMap<(String, String), Arc<HashSet<String>>>;

/// What a file defined at a commit; kept, since a commit doesn't change.
fn names_at(root: &Path, commit: &str, rel: &str) -> Option<Arc<HashSet<String>>> {
    static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
    let key = (commit.to_string(), rel.to_string());
    if let Some(n) = KEPT.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return Some(n.clone());
    }
    let n = Arc::new(names(rel, &git::read(root, &["show", &format!("{commit}:{rel}")])?));
    let mut g = KEPT.lock().unwrap();
    let kept = g.get_or_insert_with(HashMap::new);
    if kept.len() > 2000 {
        kept.clear();
    }
    kept.insert(key, n.clone());
    Some(n)
}

/// What `rel` defined where the branch started and no longer does: names of four letters or more
/// that the project defines once, so another one's uses aren't mistaken for its.
fn gone(idx: &CodeIndex, root: &Path, rel: &str) -> Vec<String> {
    if crate::index::Lang::from_path(Path::new(rel)).is_none() {
        return vec![];
    }
    let Some(before) = start(root).and_then(|mb| names_at(root, &mb, rel)) else { return vec![] };
    let after = names(rel, &std::fs::read_to_string(root.join(rel)).unwrap_or_default());
    let mut out: Vec<String> = before
        .iter()
        .filter(|n| n.len() >= 4 && !after.contains(*n) && idx.definitions_named(n) <= 1)
        .cloned()
        .collect();
    out.sort();
    out.truncate(3);
    out
}

pub(super) fn removed(hub: &Hub, p: &Project, idx: &CodeIndex, root: &Path, rel: &str, items: &mut Vec<Item>) {
    let names = gone(idx, root, rel);
    if names.is_empty() {
        return;
    }
    let rep = hub.conflicts.lock().unwrap().get(&p.id).cloned();
    for name in names {
        let users = crate::hub::conflicts::breaks::elsewhere(rep.as_deref(), root, &name);
        if users.is_empty() {
            continue;
        }
        let list: Vec<String> = users.iter().take(5).map(|(who, at)| format!("{who} (`{at}`)")).collect();
        items.push(Item {
            key: format!("elsewhere:{name}"),
            kind: "elsewhere",
            text: format!(
                "You removed `{name}` from `{rel}`, and work your checkout doesn't show uses it: {}.",
                list.join("; ")
            ),
            reason: "it breaks when both merge: keep the name until they move off it, or tell their authors".into(),
        });
    }
}
