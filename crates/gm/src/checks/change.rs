//! The change a run looks at: the base revision, the files changed since it, and which of the
//! base's files were modified or deleted.

use std::collections::BTreeSet;
use std::path::Path;

use super::BaseInfo;
use crate::git;

fn nul_list(s: &str) -> Vec<String> {
    s.split('\0').filter(|x| !x.is_empty()).map(String::from).collect()
}

pub(super) fn in_git(root: &Path) -> bool {
    git::read(root, &["rev-parse", "--is-inside-work-tree"]).is_some()
}

/// Pick the base revision: `requested`, else the checks file's `base:`, else the branch this
/// checkout's change is measured against (see [`crate::branches::base`]), else HEAD. The
/// result says which one and why.
pub fn resolve_base(root: &Path, requested: Option<&str>, configured: Option<&str>) -> BaseInfo {
    if !in_git(root) {
        return BaseInfo { note: Some("not a git repository".into()), ..Default::default() };
    }
    let mut info = BaseInfo { git: true, ..Default::default() };
    let Some(head) = git::read(root, &["rev-parse", "--verify", "-q", "HEAD"]).map(|s| s.trim().to_string()) else {
        info.note = Some("no commits yet".into());
        return info;
    };
    let requested = requested.filter(|s| !s.trim().is_empty());
    let configured = configured.filter(|s| !s.trim().is_empty());
    let (name, why) = match (requested, configured) {
        (Some(r), _) => (r.to_string(), "asked for".to_string()),
        (None, Some(c)) => (c.to_string(), "`base:` in .gittem/checks.yaml".to_string()),
        (None, None) => match crate::branches::base(root) {
            Some(b) => (b.name, b.why),
            None => ("HEAD".to_string(), "no default branch found: the last commit".to_string()),
        },
    };
    let Some(sha) =
        git::read(root, &["rev-parse", "--verify", "-q", &format!("{name}^{{commit}}")]).map(|s| s.trim().to_string())
    else {
        info.note = Some(format!("base `{name}` not found"));
        return info;
    };
    let mb = git::read(root, &["merge-base", &sha, &head]).map(|s| s.trim().to_string()).unwrap_or(sha);
    info.base = Some(name);
    info.base_sha = Some(mb);
    info.reason = Some(why);
    info
}

/// Files changed vs the base commit: committed since the merge-base, staged, unstaged and
/// untracked (not ignored). Paths are relative to `root`.
pub fn changed_files(root: &Path, base: &BaseInfo) -> Option<Vec<String>> {
    if !base.git {
        return None;
    }
    let mut set = BTreeSet::new();
    match &base.base_sha {
        Some(sha) => {
            set.extend(nul_list(&git::read(root, &["diff", "--name-only", "--no-renames", "--relative", "-z", sha])?))
        }
        None if base.note.is_some() && base.note.as_deref().unwrap_or("").starts_with("no commits") => {
            set.extend(nul_list(&git::read(root, &["ls-files", "-z", "--cached"])?));
        }
        None => return None,
    }
    // Kept between asks while the hub's watcher sees nothing that could change it.
    let untracked = crate::untracked::files(root, || {
        git::read(root, &["ls-files", "-z", "--others", "--exclude-standard"]).map(|o| nul_list(&o))
    })?;
    set.extend(untracked.iter().cloned());
    Some(set.into_iter().collect())
}

/// Files that existed in the base commit and were modified (`M`) or deleted (`D`) since.
pub(super) fn modified_since(root: &Path, sha: &str) -> Vec<(String, char)> {
    let Some(out) = git::read(root, &["diff", "--name-status", "--no-renames", "--relative", "-z", sha]) else {
        return vec![];
    };
    let parts = nul_list(&out);
    parts
        .chunks(2)
        .filter_map(|c| {
            let status = c.first()?.chars().next()?;
            let path = c.get(1)?.clone();
            matches!(status, 'M' | 'D' | 'T').then_some((path, status))
        })
        .collect()
}

/// First changed line of `path` vs `sha` (for pointing at an edit).
pub(super) fn first_changed_line(root: &Path, sha: &str, path: &str) -> Option<usize> {
    let out = git::read(root, &["diff", "-U0", "--relative", sha, "--", path])?;
    let hunk = out.lines().find(|l| l.starts_with("@@"))?;
    let plus = hunk.split_whitespace().find(|w| w.starts_with('+'))?;
    plus.trim_start_matches('+').split(',').next()?.parse::<usize>().ok().map(|n| n.max(1))
}
