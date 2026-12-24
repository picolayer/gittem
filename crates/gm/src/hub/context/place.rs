//! Which project and checkout a path is in, and a shell command works in: agents often stay in the
//! main checkout and start each command with `cd ../worktree &&`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Hub, Item, Project, Request};
use crate::testruns::folder;

pub(crate) fn canon(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    // A file not written yet: its folder, then its name.
    match (p.parent().and_then(|d| d.canonicalize().ok()), p.file_name()) {
        (Some(d), Some(n)) => d.join(n),
        _ => p.to_path_buf(),
    }
}

/// A project and one of its checkouts: its main folder or a worktree.
pub(super) type Place = (Arc<Project>, PathBuf);

/// The project and the checkout a request's path, or its folder, is in.
pub(super) fn locate(hub: &Hub, req: &Request) -> Option<Place> {
    let probe = req.path.as_deref().filter(|f| f.starts_with('/')).or(req.cwd.as_deref()).map(|f| canon(Path::new(f)));
    if let Some(id) = req.project.as_deref().filter(|s| !s.is_empty()) {
        let p = hub.project(Some(id)).ok()?;
        let root = probe.as_ref().and_then(|f| checkout_of(hub, &p, f)).unwrap_or_else(|| p.path.clone());
        return Some((p, root));
    }
    let Some(probe) = probe else {
        let p = hub.project(None).ok()?;
        let root = p.path.clone();
        return Some((p, root));
    };
    of(hub, &probe)
}

/// The project and the checkout that hold a canonical path.
pub(super) fn of(hub: &Hub, probe: &Path) -> Option<Place> {
    let projects = hub.projects.read().unwrap().clone();
    let mut best: Option<Place> = None;
    for p in &projects {
        if let Some(r) = checkout_of(hub, p, probe)
            && best.as_ref().is_none_or(|(_, b)| r.as_os_str().len() > b.as_os_str().len())
        {
            best = Some((p.clone(), r));
        }
    }
    // A worktree made a moment ago isn't in the hub's list yet.
    if let Some(top) = folder::checkout(probe)
        && best.as_ref().is_none_or(|(_, b)| top != *b && top.starts_with(b))
        && let Some(main) = main_of(&top)
        && let Some(p) = projects.iter().find(|p| canon(&p.path) == main)
    {
        return Some((p.clone(), top));
    }
    best
}

fn checkout_of(hub: &Hub, p: &Project, probe: &Path) -> Option<PathBuf> {
    let mut roots = vec![canon(&p.path)];
    if let Some(ws) = hub.worktrees.lock().unwrap().get(&p.id) {
        roots.extend(ws.iter().map(|w| canon(Path::new(&w.path))));
    }
    roots.into_iter().filter(|r| probe.starts_with(r)).max_by_key(|r| r.as_os_str().len())
}

/// The main checkout of a linked worktree, from its `.git` file.
fn main_of(top: &Path) -> Option<PathBuf> {
    let link = std::fs::read_to_string(top.join(".git")).ok()?;
    let dir = canon(&top.join(link.trim().strip_prefix("gitdir:")?.trim()));
    let git = dir.parent().filter(|d| d.ends_with("worktrees"))?.parent()?;
    git.ends_with(".git").then(|| git.parent().map(canon)).flatten()
}

/// The checkouts a request's shell command worked in, the one it ended in last, and whether that
/// is all of them. Without a command: the one the request is from.
pub(super) fn worked(hub: &Hub, req: &Request, here: Option<&Place>) -> (Vec<Place>, bool) {
    let (Some(cmd), Some(cwd), None) = (req.command.as_deref(), req.cwd.as_deref(), &req.project) else {
        return (here.cloned().into_iter().collect(), true);
    };
    let w = folder::worked(cmd, Path::new(cwd));
    let mut out: Vec<Place> = Vec::new();
    for d in &w.folders {
        let Some(place) =
            here.filter(|(_, r)| folder::checkout(d).is_some_and(|c| c == *r)).cloned().or_else(|| of(hub, d))
        else {
            continue;
        };
        out.retain(|(_, r)| *r != place.1);
        out.push(place);
    }
    // A script run from another folder may still change this checkout.
    if let Some(h) = here.filter(|h| (out.is_empty() || !w.sure) && !out.iter().any(|(_, r)| *r == h.1)) {
        out.insert(0, h.clone());
    }
    (out, w.sure)
}

/// A session's edits by the checkout they are in. A checkout that was removed since has none.
pub(super) fn by_checkout(hub: &Hub, edited: &HashMap<PathBuf, u64>) -> Vec<(Place, HashMap<PathBuf, u64>)> {
    let mut folders: HashMap<PathBuf, Option<usize>> = HashMap::new();
    let mut out: Vec<(Place, HashMap<PathBuf, u64>)> = Vec::new();
    for (f, at) in edited {
        let dir = f.parent().unwrap_or(f).to_path_buf();
        let i = *folders.entry(dir).or_insert_with_key(|d| {
            let place = of(hub, d).filter(|(_, r)| r.is_dir())?;
            Some(out.iter().position(|((_, r), _)| *r == place.1).unwrap_or_else(|| {
                out.push((place, HashMap::new()));
                out.len() - 1
            }))
        });
        if let Some(i) = i {
            out[i].1.insert(f.clone(), *at);
        }
    }
    // The last worked in first.
    out.sort_by_key(|(_, files)| std::cmp::Reverse(files.values().max().copied()));
    out
}

/// Say which checkout items are about, when it isn't the one the agent is in.
pub(super) fn name(items: &mut [Item], root: &Path) {
    for i in items {
        i.key = format!("{}@{}", i.key, root.display());
        i.text = format!("In `{}`: {}", root.display(), i.text);
    }
}

pub(super) fn relative(root: &Path, f: &str) -> Option<String> {
    let p = Path::new(f);
    if p.is_absolute() {
        canon(p).strip_prefix(root).ok().map(|r| r.to_string_lossy().into_owned()).filter(|r| !r.is_empty())
    } else {
        Some(f.trim_start_matches("./").to_string())
    }
}
