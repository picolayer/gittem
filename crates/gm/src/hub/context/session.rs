//! The `session_start` moment: where the session works, the change so far, other work on the
//! same files and the branch's pull request; and the branch falling behind its base.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::inbox::inbox;
use super::notes::note_item;
use super::{Hub, Item, Project, canon, count, list};
use crate::git;
use crate::notes::Anchor;
use crate::text::hash;

pub(super) fn session_start(hub: &Hub, p: &Project, root: &Path, items: &mut Vec<Item>) {
    let first = items.len();
    if let Some(idx) = p.index() {
        let v = hub.context.notes(&idx, root);
        for n in v.notes.iter().filter(|n| n.anchor() == Anchor::Repo) {
            items.push(note_item(n, "on the whole repository".into()));
        }
    }
    // The notes go after where the session works.
    let notes: Vec<Item> = items.drain(first..).collect();
    session_where(hub, p, root, items);
    items.extend(notes);
}

/// The branch has fallen behind its base past the project's thresholds: say so, with the
/// command. Said again in the session only when it gets worse: another file changed on both
/// sides, or another threshold crossed. Measured again when HEAD moves, the hub fetches, or 30 s
/// pass (uncommitted edits count too).
pub(super) fn behind(root: &Path, items: &mut Vec<Item>) {
    type Seen = HashMap<PathBuf, (Instant, String, Option<crate::branches::Behind>)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let s = crate::branches::settings(root);
    let stamp = format!(
        "{}:{}",
        git::read_trimmed(root, &["rev-parse", "HEAD"]).unwrap_or_default(),
        crate::branches::fetches()
    );
    let cached = SEEN
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get(root)
        .filter(|(at, st, _)| at.elapsed() < Duration::from_secs(30) && *st == stamp)
        .map(|(_, _, b)| b.clone());
    let b = match cached {
        Some(b) => b,
        None => {
            let b = crate::branches::behind(root, &s, None);
            SEEN.lock()
                .unwrap()
                .get_or_insert_with(HashMap::new)
                .insert(root.to_path_buf(), (Instant::now(), stamp, b.clone()));
            b
        }
    };
    let Some(b) = b.filter(|b| b.rebase) else { return };
    let worse = format!(
        "{}{}{}",
        u8::from(b.behind >= s.rebase_after_commits),
        u8::from(b.days >= s.rebase_after_days),
        b.both_changed.join(",")
    );
    let worse = format!("{worse}|{}", b.instructions.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>().join(","));
    items.push(Item {
        key: format!("behind:{}:{:x}", b.base, hash(&worse)),
        kind: "behind",
        text: crate::branches::advice(&b),
        reason: format!("{}; the hub keeps `{}` fetched", b.why.as_deref().unwrap_or("behind its base"), b.base),
    });
}

fn session_where(hub: &Hub, p: &Project, root: &Path, items: &mut Vec<Item>) {
    let branch = git::read_trimmed(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let base = crate::checks::resolve_base(root, None, None);
    let changed = crate::checks::changed_files(root, &base).unwrap_or_default();
    let where_ = match &branch {
        Some(b) => format!("Project `{}`, branch `{b}`, in `{}`.", p.id, root.display()),
        None => format!("Project `{}`, in `{}` (detached HEAD).", p.id, root.display()),
    };
    let against = match (&base.base, &base.reason) {
        (Some(b), Some(why)) => format!("`{b}` ({why})"),
        (Some(b), None) => format!("`{b}`"),
        _ => "the base".into(),
    };
    let change = if changed.is_empty() {
        format!(" No changes yet against {against}.")
    } else {
        format!(" {} changed against {against}: {}.", count(changed.len(), "file"), list(&changed, 8))
    };
    items.push(Item {
        key: "where".into(),
        kind: "where",
        text: format!("{where_}{change}"),
        reason: "where this session works".into(),
    });
    behind(root, items);
    if let Some(h) = crate::commit_hooks::check(root).into_iter().next() {
        items.push(Item {
            key: format!("hooks:{:x}", hash(&h.title)),
            kind: "hooks",
            text: format!("Commit hooks: {}. To fix it: `{}`; ask the person first.", h.title, h.fix),
            reason: "commits here skip or fail the repository's checks".into(),
        });
    }

    // Other work in flight on the same files.
    if let Some(r) = hub.conflicts.lock().unwrap().get(&p.id).cloned() {
        let me = canon(root).to_string_lossy().into_owned();
        let label: HashMap<&str, String> = r
            .work
            .iter()
            .map(|w| (w.id.as_str(), format!("{}{}", w.label, w.pr.map(|n| format!(" (PR #{n})")).unwrap_or_default())))
            .collect();
        let mut lines = Vec::new();
        for f in &changed {
            let others: Vec<String> = r
                .in_flight
                .get(f)
                .map(|ids| {
                    ids.iter()
                        .filter(|i| canon(Path::new(i.as_str())).to_string_lossy() != me && i.as_str() != me)
                        .filter_map(|i| label.get(i.as_str()).cloned())
                        .collect()
                })
                .unwrap_or_default();
            if !others.is_empty() {
                lines.push(format!("`{f}`: {}", others.join(", ")));
            }
        }
        // Work that removes what other work starts using: one of them breaks at merge.
        let mine = |id: &str| canon(Path::new(id)).to_string_lossy() == me || id == me;
        let breaks: Vec<String> = r
            .breaks
            .iter()
            .filter_map(|b| {
                let other = |id: &str| label.get(id).cloned().unwrap_or_else(|| id.to_string());
                if mine(&b.removes) {
                    Some(format!("you remove `{}`, which {} starts using at `{}`", b.name, other(&b.user), b.used_at))
                } else if mine(&b.user) {
                    Some(format!(
                        "{} removes `{}`, which you start using at `{}`",
                        other(&b.removes),
                        b.name,
                        b.used_at
                    ))
                } else {
                    None
                }
            })
            .take(3)
            .collect();
        if !breaks.is_empty() {
            items.push(Item {
                key: "breaks".into(),
                kind: "breaks",
                text: format!("Other work in flight breaks with yours at merge: {}.", breaks.join("; ")),
                reason:
                    "whichever merges second won't build; agree who changes first, or keep the name until both are in"
                        .into(),
            });
        }
        if !lines.is_empty() {
            let n = lines.len();
            lines.truncate(5);
            items.push(Item {
                key: "overlap".into(),
                kind: "overlap",
                text: format!("Other work in flight changes {n} of your files: {}", lines.join("; ")),
                reason: "a conflict is cheaper to avoid now than to resolve later; the `conflicts` tool has the lines"
                    .into(),
            });
        }
    }

    if let Some(b) = &branch {
        if let Some(pr) = hub
            .forge
            .known_pulls(&p.id)
            .into_iter()
            .find(|c| &c.branch == b && (c.state == "open" || c.state == "draft"))
        {
            let red = pr.checks == "failure";
            items.push(Item {
                key: format!("pr:{}", pr.number),
                kind: "ci",
                text: format!(
                    "PR #{} \"{}\" is {}: checks {}, review {}.",
                    pr.number,
                    pr.title,
                    pr.state,
                    pr.checks,
                    pr.review.replace('_', " ")
                ),
                reason: if red {
                    "CI is red on your branch: the `github` tool has the failing jobs".into()
                } else {
                    "your branch's pull request".into()
                },
            });
        }
        inbox(hub, p, root, b, &changed, items);
    }
}
