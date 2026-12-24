//! Which project and checkout a path is in.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Hub, Project, Request};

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

/// The project and the checkout (its main folder or one of its worktrees) a path is in.
pub(super) fn locate(hub: &Hub, req: &Request) -> Option<(Arc<Project>, PathBuf)> {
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
    let projects = hub.projects.read().unwrap().clone();
    let mut best: Option<(Arc<Project>, PathBuf)> = None;
    for p in projects {
        if let Some(r) = checkout_of(hub, &p, &probe)
            && best.as_ref().is_none_or(|(_, b)| r.as_os_str().len() > b.as_os_str().len())
        {
            best = Some((p, r));
        }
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

pub(super) fn relative(root: &Path, f: &str) -> Option<String> {
    let p = Path::new(f);
    if p.is_absolute() {
        canon(p).strip_prefix(root).ok().map(|r| r.to_string_lossy().into_owned()).filter(|r| !r.is_empty())
    } else {
        Some(f.trim_start_matches("./").to_string())
    }
}
